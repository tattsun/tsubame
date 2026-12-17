# Live conversion: what is shown, and when

tsubame converts while the user types, without a conversion key. Two sources
feed the display: the dictionary lane answers every key in microseconds with
a *draft*, and the neural lane answers some tens of milliseconds later with a
*verified* text that is right far more often. Shown naively, the draft
appears, changes with every key, and is then replaced by the verified text:
the display twitches.

This document describes the component that decides what is shown when
([`tsubame_core::live`](../crates/tsubame-core/src/live/mod.rs)), how the
engine host runs it for a frontend ([In the engine host](#in-the-engine-host)),
the measurements its defaults rest on, the presets, and what is still open.
All numbers are from GitHub's shared CI runners (the "Live conversion
study" workflow and the CI's neural job print every table here); the typing
is simulated or scripted, and [what that cannot
show](#what-the-simulation-cannot-show) is a section of its own. The
component, the host's part, the simulation and this document were written,
and their results read, by an AI model; nobody has typed with live
conversion yet.

## In short

* **Recommended default, `steady`:** a word converts when the next word is
  begun (or the user pauses, or presses Enter), and it appears as the model
  read it. If the model has not answered 150 ms after the word could have
  been shown (in the engine host: a wait adapted to how fast the model has
  been answering), the dictionary's draft is shown instead and corrected
  when the answer arrives. Text more than 12 kana behind the cursor no longer moves.
  What the user chose by hand is never changed by anything automatic.
* Against showing both lanes as they come (`raw`), on 60 AJIMEE-Bench
  sentences at 120 ms per key with the model at the speed of a CI runner:
  text that was already shown converted is rewritten **96.7 times per 100
  kana with `raw`, 49.1 with drafts kept to the verified words (`held`, what
  the README of the time suggested), and 5.6 with `steady`**. The rewrites reach
  back 11.5, 1.7 and 3.5 characters on average. The price: a character that
  needs converting is first shown converted 377 ms after it was typed
  (median) instead of at once.
* The final text is not worse for it: 50 of 60 sentences are right once the
  display has settled, against 48 when the engine is given the whole sentence
  at once.
* Two alternatives are provided as presets: `eager` (everything converts at
  once: 43.7 rewrites per 100 kana, nothing waits) and `calm` (a word
  converts two words behind the cursor: 1.7 rewrites, shown 720 ms after
  typing).
* The largest single effect is **not converting the word at the cursor while
  it is being typed** (36.6 → 5.6 rewrites per 100 kana). The second is
  **waiting for the model instead of showing a draft first** (9.9 → 5.6),
  which only works while the model answers within the 150 ms a word waits for
  it.
* **With mistakes and corrections** (a simulated typist who fixes typos
  with Backspace or by moving the caret back, and picks candidates for
  words shown wrong), `steady` makes about 10 rewrites per 100 kana instead
  of 5.6. Nothing the typist chose is ever shown otherwise. Typed through
  the engine host in real time, the numbers are of the same size
  ([With edits and through the host](#with-edits-and-through-the-host)).
* **Adapting** the waits to the measured model helps where the model is
  slow (at ×4 its cost: 8.7 → 6.6 rewrites per 100 kana) and changes little
  where it is fast. **Bursts** of keys (pasting, a key held down) are
  converted once they are over. Nothing wrong is shown and the model does a
  quarter of the work, but the burst stays kana until it ends.
* **A key** through the host costs about 10 µs more with live conversion
  on (57.5 against 47.2 µs at the median on a CI runner); off, nothing.
* Freezing text early is not an option: the model changes its mind about a
  word when more of the sentence arrives, and it is usually right to.
  Freezing each verified word as soon as the next one follows leaves 13 of 60
  sentences right instead of 50.
* Of the neural lane's three unmeasured heuristics, carrying the confirmed
  prefix earns its place; the dead-end rule changes one sentence in 2,167;
  the memory of dead ends does nothing measurable as shipped and does real
  damage if its safety distance is removed. All three are kept as they are.

## The component

`tsubame_core::live::Live` is a state machine. It never reads a clock, starts
a thread or talks to a model; it is given events and says what the display
is. That makes it deterministic: the same events give the same display, on
every platform, with or without a model, and its tests need no model.

| Event | Call |
| --- | --- |
| A key changed the reading, or only the pending romaji (with the caret: `Live::set_caret` first) | `Live::typed(now, session, revision, pending)` |
| A verification arrived, for this reading or an older one | `Live::verified(now, session, &verification)` |
| Time passed | `Live::tick(now, session)` |
| The user asked for the conversion now (Enter) | `Live::flush(now, session)` |
| The caret moved without the reading changing | `Live::moved(now, session, caret)` |
| The user chose a conversion by hand | `Live::decide(now, session, &phrases)` |
| The candidate list was opened or closed | `Live::set_selecting(now, session, on)` |
| The composition ended | `Live::reset()` |

Every call returns a `Step`:

* `changed`: the display is not what it was;
* `verify`: an `Order` for the neural lane (the revision to echo, the text
  that is locked and must not be argued with, whether to interrupt a running
  request, the time budget);
* `wake`: when to call `tick` if nothing else happens first.

The display is `Live::pieces()`: the composition word by word, each with its
reading, the text shown for it, a state (`Kana`, `Draft`, `Verified`,
`Manual`) and whether it is settled (nothing automatic will change it).
`Live::text()` is the same as one string.

The policy asks the dictionary lane for one thing: the best conversion of the
reading *that starts with the text it has decided to keep*
(`Session::candidates_with_prefix`). That call is what the neural lane uses
as well, and takes tens of microseconds, so a key never waits for anything
slower.

### Driving it

```rust
// On a key (the keystroke path; nothing here waits for the model):
session.set_reading(composer.kana());
let step = live.typed(now, &mut session, revision, composer.pending());
if let Some(order) = step.verify {
    let request = VerifyRequest {
        revision: order.revision,
        left_context: context.clone(),
        reading: session.reading().to_string(),
        locked: order.locked,
        time_budget: order.budget,
    };
    if order.interrupt { lane.submit(request) } else { lane.queue(request) }
}
show(live.pieces(), live.pending());
arm_timer(step.wake);

// When the lane has a result (any revision; the policy decides):
verified.admit_into(&mut session);
if let Some(verification) = verified.verification() {
    let step = live.verified(now, &mut session, &verification);
    // show, order and arm the timer as above
}
```

`crates/tsubame-cli/src/bench/live.rs` is a complete driver: the simulation
below runs exactly this loop on a virtual clock.

## The rules

The display is a prefix that is kept, followed by a tail that is free.

1. **Decided by hand.** Whatever the user chose from the candidate list, and
   everything before it. Nothing automatic changes it: not a draft, not a
   verification that was already on its way, not a timer. Only the user does,
   by choosing again or deleting into it. The neural lane is told
   (`Order::locked`) so that it does not spend passes arguing with it, and a
   result that does not line up with it is not used.
2. **Frozen.** Converted text that is `window` kana or more behind the
   cursor. Treated like text decided by hand from then on.
3. **Verified.** The words a verification agreed with. The dictionary's
   drafts keep to them (they are the prefix of the search), so typing on does
   not bring the dictionary's own reading of the start back. A later
   verification may still change them until they are frozen. A verification
   that ran out of time counts as far as the model read.
4. **The tail.** The best conversion of the rest. Whether a word of it is
   shown converted or stays kana is what most of the settings are about:
   * the last `hold` words stay kana while the user is typing;
   * a word that may be shown waits up to `patience` for a verification to
     cover it, and is shown as the draft if none comes (`tail=kana`); or is
     shown as the draft at once (`tail=draft`);
   * a reading shorter than `min` kana is not converted at all.

Around these:

* **Text never goes back to kana.** Once a character has been shown
  converted, the word it belongs to is shown converted for as long as the
  reading stands, whatever the rules above would say (the word may become
  another word; it does not un-convert). Checked for every setting by a
  randomised test and counted by every simulation run, which fails on one.
* **Late results are used as far as they still apply** (`stale=salvage`). A
  verification of an older reading is right about the words before the point
  where the reading has changed since. The word that touches that point is
  not taken: it may be growing into another word.
* **While the candidate list is open nothing moves.** Results that arrive are
  discarded, timers do nothing; when the list closes, the tail is composed
  again and a verification is ordered.
* **Enter** (`Live::flush`) shows everything that was being held back or was
  waiting for the model, converted as planned. `Step::changed` then says
  whether the user has just been shown something new, and
  `Live::planned_text` gives the same text without touching the display.
  Whether Enter commits at once or asks for a second press when something
  changed is the frontend's decision; see [what is wrong with this
  approach](#what-is-wrong-with-this-approach).
* **A request has a time budget** (`budget`, 150 ms). A request that runs out
  returns what the model has read so far; the policy shows that part as
  verified and asks again, for as long as each request gets further. Without
  a budget one long sentence can hold the lane for seconds.
* **Requests queue instead of interrupting** (`interrupt=off`). A key does
  not cancel the verification that is running; the newest request waits for
  it and replaces any other that is waiting. With a slow model, interrupting
  means that no result ever arrives while the user types.
* **With no model** (`Live::set_verification(false)`: none installed, or it
  failed) nothing is ordered and nothing waits: the same rules give a
  dictionary-only live conversion.
* **The caret.** The words held back are the ones at the caret, wherever it
  is, not the last ones; a converted word the caret is inside is shown in
  kana (the user is editing it). Editing in the middle keeps what was
  converted after the change converted; a word the change cuts through
  starts over. Moving the caret back out shows the word converted again.
* **A burst of keys** (`burst`): three keys or more in a row, each less
  than 15 ms after the one before, are not typing but a paste, a macro or
  keys that queued up. Nothing is ordered for them key by key, and the burst
  does not count as typing to hold back or freeze: once no key has come for
  three times that gap, one verification is ordered for the whole reading,
  and until it answers the burst's text stays kana (or waits `patience`, as
  any word does). Before, each key of a pasted sentence ordered its own
  verification, and the policy froze and showed drafts on the way.
* **Adapting** (`adapt`). `patience` and `pause` are starting values. Where
  the policy runs for a long time (the engine host), the answer times of
  the model and the gaps between the user's keys are measured, and each
  composition starts with patience covering nine answers in ten (1.25 × the
  90th percentile, between half and four times the configured value) and a
  pause of 2.5 × the median gap (never shorter than configured, never longer
  than 1.2 s), once at least 5 answers and 8 gaps have been seen. Gaps
  shorter than 15 ms or longer than 1.5 s are not typing and are not
  counted. The last 64 of each are kept, in memory only.

## Settings and presets

A configuration is written as a preset name, `key=value` pairs, or both:
`steady,hold=2,window=off`. `Config::parse` reads that form and `Display`
writes it.

| Key | Values | `steady` | What it does |
| --- | --- | --- | --- |
| `tail` | `kana`, `draft`, `confident:<margin>` | `kana` | What unverified text shows: kana until the model has read it, the dictionary's draft, or the draft only where no other conversion is within `margin` cost of the best |
| `patience` | ms, `off` | 150 | How long a word that could be shown waits for the model before its draft is shown. `off` waits for ever |
| `hold` | words | 1 | Words at the cursor kept in kana while typing |
| `settle` | kana | 0 | A word is shown only after its boundaries have stood for this many more kana |
| `pause` | ms | 350 | No key for this long counts as a pause: held words convert |
| `min` | kana | 2 | A shorter reading is not converted (a lone `は` stays `は`) |
| `keep` | `on`, `off` | `on` | Drafts keep to the verified words |
| `keep-last` | `on`, `off` | `off` | Also keep the word a verification ended with, if the draft still ends a word there after the next key |
| `window` | kana, `off` | 12 | Converted text this far behind the cursor is frozen |
| `freeze-after` | ms, `off` | `off` | Text unchanged on screen for this long is frozen |
| `freeze-verified` | `on`, `off` | `off` | Verified text is frozen as soon as another word follows it |
| `freeze-unverified` | `on`, `off` | `off` | The freezing rules also apply to text no verification has covered |
| `stale` | `salvage`, `drop` | `salvage` | What happens to a result for an older reading |
| `interrupt` | `on`, `off` | `off` | Whether a key cancels the running verification |
| `budget` | ms, `off` | 150 | Time budget of one request |
| `burst` | ms, `off` | 15 | Keys this close together, three or more, are a burst: converted once it is over |
| `adapt` | `on`, `off` | `on` | `patience` and `pause` follow the measured model and typist (in the engine host) |

The presets:

| Preset | Differs from `steady` in | In words |
| --- | --- | --- |
| **`steady`** (default) | | One word behind the cursor, as the model read it |
| **`eager`** | `tail=draft`, `hold=0`, `min=1`, `keep-last=on` | Everything at once from the dictionary's draft; the model corrects afterwards |
| **`calm`** | `hold=2` | Two words behind the cursor; hardly ever changes what it has shown |
| `held` | `tail=draft`, `hold=0`, `min=1`, `window=off`, `stale=drop`, `interrupt=on`, `budget=off`, `patience=off`, `burst=off`, `adapt=off` | Baseline: the draft on every key, kept to the verified words. What the README of the time suggested before there was a policy |
| `raw` | `held` with `keep=off` | Baseline: both lanes shown as they come |

## How it is measured

`tsubame bench typing` types every sentence of a benchmark in romaji, key by
key, on a **virtual clock**, and records every display. The dictionary lane
answers at once. The model's answers are the real model's; how long they take
is a parameter.

**Model speed.** A request costs `passes × pass + tokens × token`, where
tokens are those the key-value cache does not already hold (the cache is
simulated: a request that continues the previous one pays only for what is
new). "Model cost ×1" is 11.8 ms per pass and 0.98 ms per token, fitted to
the 3,913 model calls of the typing benchmark on a GitHub-hosted runner (AMD
EPYC 7763, four logical cores, no GPU), where a key's verification took a
median of 35 ms. Two other runners of the same kind gave 8.3 + 1.28 (Intel
Xeon Platinum 8573C) and 8.0 + 0.99 (AMD EPYC 9V74): the same order, not the
same machine. ×0.5 is a machine twice as fast; ×4 or ×10 one that much
slower, or busy; `none` is no model at all. Nothing in the tables depends on
the speed of the machine that ran the simulation: only the model's answers
come from it.

**Typing pace.** A key every 60, 120 or 250 ms, or `bursty`: 70 to 130 ms
between keys, a pause of 0.4 to 0.9 s after punctuation and, three times in
ten, 0.3 to 0.7 s after a kana that can be a particle. Enter is pressed one
key interval after the last key.

**What is counted.**

* **Rewrites per 100 kana**: displays in which text that was already shown
  *converted* is replaced by other text. Kana turning into its conversion for
  the first time is not a rewrite: it is the conversion that was asked for.
  *On key* and *late* say whether the rewrite came with a key or between keys
  (a result or a timer); late ones are the ones nothing the user did
  explains. *Far* are those that start 10 or more displayed characters behind
  the cursor.
* **Reach**: displayed characters from the first replaced one to the cursor,
  mean and 95th percentile.
* **First shown / final form**: for every character the reference writes as
  something other than the kana typed, the time from typing it until it is
  first shown converted, and until it shows what it ends as (if that is
  right).
* **Share of time wrong / waiting**: of all character-time on screen while
  typing, how much showed text the reference does not have (and how much of
  that was corrected later; the rest is what the engine gets wrong anyway),
  and how much was kana still waiting to be converted.
* **Correct**: sentences right *as displayed* when Enter follows the last
  key; right if that Enter converts what is still kana (*enter*); in how many
  sentences it then commits text the typist had not seen (*unseen*); right
  once everything has settled (*end*); right when the engine is given the
  whole sentence at once (*whole*); and whether the settled text is that
  whole-sentence result (*same*).
* **Model**: share of the typing time the model was computing, the median
  time from a key to its result, and forward passes per kana typed.

"Right" is judged word by word along the reference's path through the
lattice. Sentences whose reference the lattice cannot write are left out of
the time-based measures and count as wrong in the sentence counts.

The sets: the first 60 sentences of AJIMEE-Bench, and every 36th sentence of
the KNB dev set (60 sentences from all authors). The KNB held-out set was not
run or looked at for any of this.

**Typists.** The *exact* typist types every reading right, as above. The
*editing* typist (`--typist editing`) mistypes a vowel in 55 of 1,000 kana:
40 it notices after 250 to 450 ms and fixes with Backspace and the right
keys; 15 it notices only 3 to 8 kana later, moves the caret back to them,
fixes them there and moves the caret to the end again. It looks at the
display for 250 ms after each `。`, `、`, `！` or `？` and for 400 ms after
its last key, and where a complete word before the caret is shown wrong it
opens the candidates, takes 500 ms, and picks the reference's words up to
that one (`decide`). For it the measures follow edits anywhere in the
reading: a display the typist caused by moving the caret or choosing is not
a rewrite, nor is a word that became part of the word being edited (it is
shown in kana while the caret is in it); the time-based measures look only
at the part of the reading that agrees with the reference. Text the typist
chose that is later shown otherwise is counted, and fails the run, like text
going back to kana.

**Adapting.** As in the host, the policy's `patience` and `pause` adapt to
the answer times and key gaps of the sentences typed before (`adapt=on`, the
default). The tables in the sections that follow were measured before
`adapt` and `burst` existed, and are what `adapt=off,burst=off` gives; what
the two change is in [With edits and through the
host](#with-edits-and-through-the-host).

**Through the host.** `bench typing --through-host --live` replays the same
typists' actions against a real `tsubame-host`, in real time, with live
conversion switched on as a user would: every key is an `EDIT`, the
displays come in the replies and pushed by the host, and they are measured
in the same way. It also times every key's round trip, against the same
keys sent with live conversion off.

## One sentence, display by display

The middle of `たとえばちょっこうざひょうへいめんじょうの…` (AJIMEE-Bench), typed at 120 ms per
key with model cost ×1: every change of the display while `ちょっこうざひょうへいめんじょう`
arrives. Each line has the time, whether a key caused it, and the words. `?`
marks an unverified draft; brackets mark a word that is being kept as the
kana typed. A word outside brackets that reads like its kana (`ちょ`, `っ`) is a
fragment the model left as it is: on screen nothing distinguishes it, and
nothing changes when it is taken up into a longer word.

Both lanes as they come (`raw`): every key brings the dictionary's `直行` back,
and every result corrects it to `直交` again.

```text
   1200 ms key  例えば? ちょ?
   1219 ms      例えば ちょ
   1440 ms key  例えば? チョッ?
   1474 ms      例えば ちょ っ
   1560 ms key  例えば? ちょ? っ? こ?
   1580 ms      例えば ちょ っ こ
   1680 ms key  例えば? 直行?
   1714 ms      例えば 直行
   1920 ms key  例えば? 直行? 座?
   1953 ms      例えば 直交 座
   2280 ms key  例えば? 直行? 座? ヒョ?
   2302 ms      例えば 直交 座 ヒョ
   2400 ms key  例えば? 直行? 座標?
   2420 ms      例えば 直交 座標
   2640 ms key  例えば? 直行? 座標? へ?
   2661 ms      例えば 直交 座標 へ
   2760 ms key  例えば? 直行? 座標? 兵?
   2794 ms      例えば 直交 座標 平
   3000 ms key  例えば? 直行? 座標? 兵? 目?
   3050 ms      例えば 直交 座標 兵 眼
   3240 ms key  例えば? 直行? 座標? 平面?
   3276 ms      例えば 直交 座標 平面
   3360 ms key  例えば? 直行? 座標? 平面? 所?
   3397 ms      例えば 直交 座標 平面 所
   3480 ms key  例えば? 直行? 座標? 平面上?
   3503 ms      例えば 直交 座標 平面上
```

The default (`steady`): the word at the cursor stays kana, and a word appears
once, as the model read it. The one rewrite here is `兵`, a fragment of the
half-typed `へいめん`, becoming `平面` ([more on
that](#what-is-wrong-with-this-approach)).

```text
   1200 ms key  (たとえば) (ちょ)
   1219 ms      例えば (ちょ)
   1440 ms key  例えば (ちょっ)
   1474 ms      例えば ちょ (っ)
   1560 ms key  例えば ちょ (っ) (こ)
   1580 ms      例えば ちょ っ (こ)
   1680 ms key  例えば ちょ っ (こう)
   1714 ms      例えば (ちょっこう)
   1920 ms key  例えば (ちょっこう) (ざ)
   1953 ms      例えば 直交 (ざ)
   2280 ms key  例えば 直交 (ざ) (ひょ)
   2302 ms      例えば 直交 座 (ひょ)
   2400 ms key  例えば 直交 座 (ひょう)
   2420 ms      例えば 直交 座標
   2640 ms key  例えば 直交 座標? (へ)
   2661 ms      例えば 直交 座標 (へ)
   2760 ms key  例えば 直交 座標 (へい)
   3000 ms key  例えば 直交 座標 (へい) (め)
   3050 ms      例えば 直交 座標 兵 (め)
   3240 ms key  例えば 直交 座標 兵 (めん)
   3276 ms      例えば 直交 座標 平面
   3360 ms key  例えば 直交 座標 平面? (じょ)
   3397 ms      例えば 直交 座標 平面 (じょ)
   3480 ms key  例えば 直交 座標 平面 (じょう)
   3503 ms      例えば 直交 座標 平面上
```

## The presets, measured

AJIMEE-Bench, 60 sentences (1,746 kana), 120 ms per key, model cost ×1.
Rewrites are per 100 kana, reach in characters, times in milliseconds
(medians), "wrong" and "kana waiting" shares of the time on screen, and the
"right" columns sentences of 60.

| Policy | Rewrites | on key | late | far | Reach | First shown | Final form | Wrong | Kana waiting | Right at Enter | Right, settled |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `raw` | 96.7 | 50.3 | 46.5 | 41.89 | 11.5 | 0 | 360 | 7.1% | 1.6% | 49 | 49 |
| `held` | 49.1 | 24.6 | 24.5 | 0.23 | 1.7 | 0 | 288 | 6.0% | 1.6% | 49 | 49 |
| `eager` | 43.7 | 20.1 | 23.7 | 0.11 | 1.6 | 0 | 278 | 5.9% | 1.5% | 50 | 50 |
| `steady` | 5.6 | 1.0 | 4.6 | 0.11 | 3.5 | 377 | 504 | 3.9% | 6.8% | 50 | 50 |
| `calm` | 1.7 | 0.3 | 1.4 | 0.11 | 4.2 | 720 | 776 | 2.3% | 12.9% | 50 | 50 |

Reading it:

* `raw` rewrites converted text about once per kana typed, and four times in
  ten the rewrite starts ten or more characters back: the whole line jumps.
  Keeping drafts to the verified words (`held`) halves the count and, more
  importantly, confines the rewrites to the last word or two (reach 1.7
  instead of 11.5).
* What is left in `held` and `eager` is the word at the cursor being
  converted before it is finished: `きょ` is shown as a word, then `きょう` as
  another. `steady` does not show it until the next word has begun, which
  removes nearly all rewrites that come *with* a key (20.1 → 1.0), and shows
  the word as the model read it rather than as the dictionary's draft, which
  removes most of those that come *between* keys.
* What is left in `steady` (5.6 per 100 kana: about one and a half per
  sentence of 29 kana) is the model changing its mind about a word once more
  of the sentence is there, and fragments of a half-typed word that were
  converted as words. `calm` waits one word longer, by which time it has
  usually done so.
* The cost is in the "first shown" and "kana waiting" columns: with `steady`
  a character waits a median of 377 ms to be converted, about three keys at
  this pace; with `calm` twice that. At every moment about 6.8% of what is on
  screen is kana that will still be converted (12.9% with `calm`, 1.5% with
  `eager`).
* Less wrong text is on screen with `steady` than with `eager` (3.9% against
  5.9% of the time), because the dictionary's draft, which is wrong somewhere
  in half of these sentences, is mostly never shown.
* The presets end with the same text, give or take a sentence. See [the final
  text](#the-final-text) below.

### A slower model, or none

The same sentences and pace with the model half, twice, four and ten times as
expensive, and with no model at all. "Model busy" is the share of the typing
time the model was computing, "key to result" the median time from a key to
the result for it. At ×4 a result takes about as long as the gap between two
keys; at ×10 the model cannot keep up (busy the whole time) and its answers
are for readings several keys old.

| Model cost | Policy | Rewrites | far | Reach | First shown | Wrong | Right at Enter | Right, settled | Model busy | Key to result |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×0.5 | `held` | 49.2 | 0.23 | 1.7 | 0 | 5.8% | 49 | 49 | 8% | 16 |
|  | `eager` | 43.7 | 0.11 | 1.6 | 0 | 5.7% | 50 | 50 | 8% | 16 |
|  | `steady` | 5.6 | 0.11 | 3.5 | 368 | 3.9% | 50 | 50 | 8% | 16 |
|  | `calm` | 1.7 | 0.11 | 4.2 | 720 | 2.3% | 50 | 50 | 8% | 16 |
| ×2 | `held` | 47.7 | 0.17 | 1.7 | 0 | 6.4% | 47 | 49 | 33% | 63 |
|  | `eager` | 43.2 | 0.11 | 1.6 | 0 | 6.3% | 49 | 50 | 34% | 63 |
|  | `steady` | 5.8 | 0.17 | 3.5 | 395 | 3.9% | 47 | 50 | 34% | 63 |
|  | `calm` | 1.8 | 0.17 | 4.3 | 720 | 2.4% | 47 | 50 | 34% | 63 |
| ×4 | `held` | 41.7 | 0.11 | 1.7 | 0 | 8.1% | 37 | 50 | 63% | 114 |
|  | `eager` | 41.9 | 0.11 | 1.8 | 0 | 7.2% | 40 | 51 | 65% | 118 |
|  | `steady` | 8.7 | 0.11 | 3.5 | 450 | 4.2% | 39 | 51 | 65% | 118 |
|  | `calm` | 2.9 | 0.11 | 5.1 | 720 | 2.7% | 39 | 51 | 65% | 118 |
| ×10 | `held` | 31.0 | 1.26 | 2.5 | 0 | 13.1% | 24 | 48 | 110% | 206 |
|  | `eager` | 37.7 | 0.17 | 2.1 | 0 | 8.3% | 37 | 51 | 105% | 206 |
|  | `steady` | 10.1 | 0.11 | 3.8 | 510 | 5.0% | 40 | 51 | 105% | 206 |
|  | `calm` | 3.8 | 0.17 | 5.8 | 840 | 3.9% | 40 | 51 | 105% | 206 |
| none | `held` | 28.9 | 0.00 | 1.6 | 0 | 12.5% | 30 | 30 | - | - |
|  | `eager` | 28.9 | 0.00 | 1.6 | 0 | 12.5% | 30 | 30 | - | - |
|  | `steady` | 5.8 | 0.00 | 2.7 | 360 | 9.8% | 30 | 30 | - | - |
|  | `calm` | 0.6 | 0.00 | 4.8 | 720 | 7.9% | 30 | 30 | - | - |

* `steady` degrades in steps. Up to ×2 the model answers within the 150 ms a
  word waits for it, and nothing changes but the delay. From ×4 on, more and
  more words are shown as the dictionary's draft after 150 ms and corrected
  when the answer comes: more rewrites (8.7 per 100 kana at ×4, 10.1 at ×10),
  still a fraction of `eager`'s, and still confined to the last few
  characters.
* The final text does not suffer: late results are applied as far as they
  still hold, and the reading as it stands at the end is always verified.
  What suffers is the text **at Enter**, if Enter follows the last key at
  once: at ×10, 40 of 60 sentences are right at that moment against 51 a
  moment later. With a slow model, a typist who never pauses gets something
  between the dictionary's accuracy and the model's.
* `held` and `raw`, which interrupt the model on every key and drop late
  results, get almost no verification through while the user types at ×10
  (0.28 forward passes per kana instead of 0.85): the display is the
  dictionary's until the user stops, then changes all at once, far back.
* With no model the policy is a dictionary-only live conversion: the same
  hold-back rule, 5.8 rewrites per 100 kana for `steady` against 28.9 for
  `eager`, and the dictionary's accuracy (30 of 60).

### Typing pace

| Pace, model cost | Policy | Rewrites | far | First shown | Final form | Kana waiting | Right at Enter | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 60 ms, ×1 | `eager` | 43.2 | 0.11 | 0 | 159 | 1.6% | 49 | 50 |
|  | `steady` | 5.6 | 0.17 | 203 | 269 | 7.4% | 47 | 50 |
|  | `calm` | 1.8 | 0.17 | 420 | 420 | 12.9% | 47 | 50 |
| 60 ms, ×4 | `eager` | 37.5 | 0.11 | 0 | 240 | 2.3% | 35 | 51 |
|  | `steady` | 5.4 | 0.11 | 348 | 417 | 11.8% | 39 | 51 |
|  | `calm` | 3.3 | 0.11 | 427 | 480 | 14.5% | 39 | 51 |
| 250 ms, ×1 | `eager` | 43.7 | 0.11 | 0 | 538 | 1.5% | 50 | 50 |
|  | `steady` | 5.6 | 0.11 | 767 | 1021 | 6.5% | 50 | 50 |
|  | `calm` | 1.7 | 0.11 | 1500 | 1518 | 12.8% | 50 | 50 |
| 250 ms, ×4 | `eager` | 43.6 | 0.11 | 0 | 649 | 1.6% | 50 | 51 |
|  | `steady` | 8.9 | 0.11 | 688 | 1075 | 6.9% | 49 | 51 |
|  | `calm` | 2.1 | 0.11 | 1500 | 1500 | 12.8% | 49 | 51 |
| bursts, ×1 | `eager` | 43.7 | 0.11 | 0 | 247 | 1.4% | 50 | 50 |
|  | `steady` | 5.8 | 0.11 | 304 | 419 | 5.8% | 50 | 50 |
|  | `calm` | 2.1 | 0.11 | 648 | 677 | 10.8% | 50 | 50 |
| bursts, ×4 | `eager` | 41.8 | 0.11 | 0 | 354 | 1.7% | 38 | 51 |
|  | `steady` | 8.1 | 0.17 | 411 | 534 | 7.4% | 39 | 51 |
|  | `calm` | 3.2 | 0.23 | 639 | 709 | 10.9% | 39 | 51 |

The counts of rewrites hardly depend on the pace as long as the model keeps
up; the delays scale with it, because a word is released by the next word's
first key. A fast typist (60 ms per key) with a slow model (×4) is the hard
case: the model is always a few keys behind. The rewrites stay where they
were, but text appears later (348 ms instead of 203), more of the line is
kana, and fewer sentences are right if Enter follows the last key at once.

### Another kind of text

Every 36th sentence of the KNB dev set (blog text, 60 sentences), 120 ms per
key:

| Model cost | Policy | Rewrites | far | Reach | First shown | Wrong | Unseen | Right, settled | Whole |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `raw` | 93.9 | 56.81 | 16.3 | 0 | 8.4% | 0 | 36 | 34 |
|  | `held` | 34.1 | 0.42 | 1.9 | 0 | 8.2% | 0 | 36 | 34 |
|  | `eager` | 31.3 | 0.14 | 1.7 | 0 | 8.4% | 0 | 35 | 34 |
|  | `steady` | 2.9 | 0.19 | 4.2 | 381 | 7.1% | 1 | 35 | 34 |
|  | `calm` | 1.1 | 0.14 | 5.6 | 720 | 6.4% | 11 | 35 | 34 |
| ×4 | `raw` | 61.8 | 27.23 | 11.0 | 0 | 9.2% | 0 | 34 | 34 |
|  | `held` | 29.6 | 0.24 | 1.8 | 0 | 8.4% | 0 | 34 | 34 |
|  | `eager` | 31.0 | 0.09 | 1.8 | 0 | 8.9% | 0 | 35 | 34 |
|  | `steady` | 5.0 | 0.14 | 3.8 | 474 | 7.0% | 6 | 35 | 34 |
|  | `calm` | 1.8 | 0.14 | 5.4 | 720 | 6.3% | 11 | 35 | 34 |
| none | `raw` | 23.6 | 0.00 | 1.7 | 0 | 9.4% | 0 | 30 | - |
|  | `held` | 23.6 | 0.00 | 1.7 | 0 | 9.4% | 0 | 30 | - |
|  | `eager` | 23.6 | 0.00 | 1.7 | 0 | 9.4% | 0 | 30 | - |
|  | `steady` | 3.9 | 0.00 | 3.0 | 360 | 7.7% | 0 | 30 | - |
|  | `calm` | 0.7 | 0.00 | 4.9 | 720 | 6.5% | 13 | 30 | - |

The order of the presets and the size of the effects are the same. The
sentences end in `。`, so the last word is followed by another key and is
converted before Enter: with `steady` at ×1, one sentence of 60 has text at
Enter that the typist had not seen, instead of 19.

## With edits and through the host

The tables above come from a typist who types every sentence right, at an
even pace. This section adds three things, each measured on GitHub's shared
CI runners in the run of the pull request that brought them:

* a typist who makes and fixes mistakes;
* the time constants adapted to the measured model and typist, and bursts
  of keys;
* the same typing sent through the engine host, in real time.

As everywhere in this document, the typing is simulated or scripted, and an
AI model wrote the simulation and read its results.

**The editing typist** (`--typist editing`) types the same 60 AJIMEE-Bench
sentences. Over the run it makes:

* 54 typos that it notices and fixes at once with Backspace;
* 23 typos that it notices later and fixes by moving the caret back,
  deleting and retyping, then returning to the end;
* about 20 candidate choices: where a word before the caret is shown wrong,
  it decides the sentence's words up to there and goes on typing with them
  kept (the policy's `decide`; `DECIDE` through the host). The Windows
  frontend does not do this yet: there a choice is committed when the user
  types on ([windows-frontend.md](windows-frontend.md#live-conversion)).

The measures follow the edits:

* A frame the typist caused itself (a Backspace removing a converted word,
  an edit in the middle) is not a rewrite.
* Text after an edit in the middle is compared at its new position.
* The run fails if anything the typist chose is ever shown otherwise, or
  if converted text goes back to kana. Neither happened, in any run below.

**Before and after.** 120 ms per key, model cost ×1 and ×4. "Before" is
`steady` with this work's additions switched off (`adapt=off,burst=off`).

| Model cost | Typist | Policy | Rewrites | on key | late | First shown | Final form | Kana waiting | Wrong |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | exact | before | 5.6 | 1.0 | 4.6 | 377 | 504 | 6.8% | 3.9% |
|  |  | `steady` | 5.8 | 1.0 | 4.8 | 377 | 504 | 6.8% | 3.9% |
|  | editing | before | 9.9 | 2.9 | 7.0 | 387 | 590 | 5.4% | 5.3% |
|  |  | `steady` | 10.2 | 2.9 | 7.3 | 387 | 579 | 5.3% | 5.3% |
|  |  | `eager` | 49.1 | 21.9 | 27.1 | 0 | 397 | 1.5% | 6.8% |
|  |  | `calm` | 5.7 | 2.1 | 3.6 | 830 | 900 | 10.1% | 4.0% |
| ×4 | exact | before | 8.7 | 1.8 | 6.9 | 450 | 590 | 8.3% | 4.2% |
|  |  | `steady` | 6.6 | 1.3 | 5.3 | 482 | 610 | 8.7% | 4.2% |
|  | editing | before | 14.1 | 3.7 | 10.4 | 490 | 692 | 6.4% | 5.6% |
|  |  | `steady` | 10.8 | 2.9 | 7.9 | 517 | 710 | 6.7% | 5.5% |
|  |  | `eager` | 47.1 | 23.8 | 23.3 | 0 | 489 | 1.8% | 7.9% |
|  |  | `calm` | 6.5 | 1.9 | 4.6 | 757 | 950 | 10.1% | 4.4% |

(Times are medians in ms; "Wrong" is the share of time on screen.)

* **Mistakes and corrections nearly double the rewrites** of `steady`
  before adapting: 5.6 → 9.9 at ×1 and 8.7 → 14.1 at ×4. Rewrites on the
  key and between keys both increase (at ×1: 1.0 → 2.9 and 4.6 → 7.0).
  The order of the presets does not change: `eager` 49 and `calm` 6.
* **Adapting helps where the model is slow and costs little where it is
  fast.** At ×4 the host measures the model's answers and sets the time a
  word waits for it to 216–267 ms instead of 150. Rewrites fall from 8.7 to
  6.6 (exact) and from 14.1 to 10.8 (editing), and words appear about 30 ms
  later.
  At ×1 the measured wait is 75 ms, half the configured 150 (the floor).
  That gives 0.2–0.3 more rewrites per 100 kana with no gain in delay. The
  floor of half the configured value is a guess; it could be the configured
  value itself.
  The pause did not move at this pace (2.5 × 120 ms is under the 350 ms it
  never goes below).
* **Without a model** (dictionary only, the CI's benchmark job), `steady`
  makes 5.8 rewrites per 100 kana with the exact typist and 7.9 with the
  editing typist (`eager` 28.9 and 30.8, `calm` 0.6 and 2.7).

**Bursts.** Keys 5 ms apart (pasting, a key held down), with `adapt=off` so
that only the burst rule differs:

| Model cost | Burst rule | Rewrites | First shown | Kana waiting | Wrong | Model busy | Passes per kana |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | off | 0.6 | 82 | 29.8% | 3.8% | 128% | 0.44 |
|  | on | 0.5 | 313 | 71.2% | 0.0% | 47% | 0.11 |
| ×4 | off | 3.1 | 171 | 48.3% | 2.3% | 238% | 0.16 |
|  | on | 2.6 | 350 | 71.2% | 0.0% | 190% | 0.11 |

With the rule, a burst is converted once, when it is over:

* nothing wrong is shown;
* the model computes about a quarter as much;
* the burst stays kana until it ends, so the first conversion appears
  later (313 instead of 82 ms at ×1).

At a human pace with occasional fast runs (`bursty`), the run measures
both rules together. `steady` against `steady,adapt=off,burst=off`, in
rewrites per 100 kana:

* exact typist: 5.8 → 6.1 at ×1 and 8.1 → 5.8 at ×4;
* editing typist: 10.4 → 10.7 at ×1 and 13.2 → 9.7 at ×4.

That is the same pattern as at an even pace: the gain comes from adapting
where the model is slow.

**Through the host, in real time.** `bench typing --through-host --live`
starts the engine host with its neural lane (the model in its own process),
types the same actions into it as `EDIT`s, `DECIDE`s and a flush at Enter,
with real waits, and measures the displays it gets with the same code as
the simulation. The CI's neural job runs 6 of the sentences at 120 ms per
key:

| Typist | Policy | Rewrites | First shown | Final form | Kana waiting | Wrong |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| exact | before | 6.2 | 319 | 439 | 5.7% | 9.1% |
|  | `steady` | 6.2 | 319 | 439 | 5.7% | 9.1% |
| editing | before | 8.6 | 386 | 527 | 4.5% | 5.1% |
|  | `steady` | 8.6 | 386 | 527 | 4.5% | 5.1% |

* The host measured the model's answers and gave `steady` a wait of 94 ms
  instead of 150. On these 6 sentences that changed nothing anyone would
  see; 6 sentences are too few to tell more.
* The numbers are of the same size as the simulation's (5.6–6.6 and
  9.9–10.8 rewrites per 100 kana on 60 sentences). The two measure the
  same thing in different ways, which is the point of running both. They
  are not the same sentences, so the run is not a check of the simulation
  number for number.
* Nothing the typist chose was shown otherwise, and no converted text went
  back to kana: the run fails otherwise.

**The keystroke path.** A key of a live composition is one request, and
the host runs the policy before it replies.

The CI's benchmark job, `bench ipc` on Linux, times one key through the host
from the request until its reply:

| | p50 | p95 | p99 |
| --- | ---: | ---: | ---: |
| an empty round trip | 33.6 µs | 50.2 µs | 96.1 µs |
| a key, live conversion off | 47.2 µs | 62.5 µs | 72.9 µs |
| a key, live conversion on (`steady`) | 57.5 µs | 88.5 µs | 161.1 µs |
| the policy alone, in one process | 3.9 µs | 15.2 µs | 20.6 µs |

* Live conversion on costs about 10 µs per key at the median and 26 µs at
  the 95th percentile: the policy, and a reply that carries the display
  instead of one candidate.
* Off, it costs nothing: the requests are the ones from before. The Windows
  frontend asks whether live conversion is on when a key is released or
  the focus changes, never while a key is pressed
  ([windows-frontend.md](windows-frontend.md#live-conversion)).
* Through the host in real time, with the model computing on the same
  4-core runner, a key took 174 µs at the median with live conversion off
  and 166–182 µs with it on (95th percentile 246 and 280–321 µs, 348 to 380
  keys per row). The difference is within what the model's work on the
  same cores moves.
* All of this is well under the 2 ms goal for a key.

## How each setting was decided

One setting changed at a time, starting from `steady`. AJIMEE-Bench, 60
sentences, 120 ms per key, at model cost ×1 and ×10, and ×4 where it says
something the other two do not (the workflow prints all three for every
table).

### How many words are held back (`hold`)

| Model cost | Policy | Rewrites | on key | late | Reach | First shown | Kana waiting | Unseen | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady,hold=0` | 36.6 | 24.2 | 12.3 | 1.7 | 31 | 1.9% | 0 | 50 |
|  | `steady` | 5.6 | 1.0 | 4.6 | 3.5 | 377 | 6.8% | 19 | 50 |
|  | `steady,hold=2` | 1.7 | 0.3 | 1.4 | 4.2 | 720 | 12.9% | 40 | 50 |
|  | `steady,hold=3` | 0.3 | 0.0 | 0.3 | 6.6 | 1200 | 20.5% | 51 | 50 |
| ×10 | `steady,hold=0` | 32.3 | 23.3 | 9.1 | 2.2 | 150 | 3.7% | 9 | 51 |
|  | `steady` | 10.1 | 4.2 | 5.9 | 3.8 | 510 | 9.3% | 29 | 51 |
|  | `steady,hold=2` | 3.8 | 0.3 | 3.6 | 5.8 | 840 | 14.1% | 40 | 51 |
|  | `steady,hold=3` | 1.9 | 0.0 | 1.9 | 6.8 | 1190 | 19.2% | 52 | 51 |

The largest effect of all. `hold=0` rewrites the word being typed on nearly
every key. Each further word held back removes most of what is left, and adds
the length of a word to the delay. `hold=1` is the default because it removes
most of the rewrites for one word of delay; `hold=2` is offered as `calm`;
with `hold=3` a fifth of what is on screen is kana waiting.

### Wait for the model, or show the draft (`tail`, `patience`, `keep-last`)

| Model cost | Policy | Rewrites | on key | late | First shown | Final form | Wrong | Right at Enter | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady,patience=0` | 9.9 | 1.4 | 8.5 | 350 | 480 | 4.1% | 50 | 50 |
|  | `steady,patience=60` | 6.9 | 1.1 | 5.8 | 350 | 503 | 3.9% | 50 | 50 |
|  | `steady` | 5.6 | 1.0 | 4.6 | 377 | 504 | 3.9% | 50 | 50 |
|  | `steady,patience=400` | 5.6 | 1.0 | 4.6 | 377 | 504 | 3.9% | 50 | 50 |
|  | `steady,patience=off` | 5.6 | 1.0 | 4.6 | 377 | 504 | 3.9% | 50 | 50 |
| ×4 | `steady,patience=0` | 12.8 | 3.8 | 8.9 | 360 | 522 | 4.9% | 39 | 51 |
|  | `steady,patience=60` | 12.8 | 3.8 | 8.9 | 420 | 540 | 4.6% | 39 | 51 |
|  | `steady` | 8.7 | 1.8 | 6.9 | 450 | 590 | 4.2% | 39 | 51 |
|  | `steady,patience=400` | 5.9 | 1.0 | 4.9 | 495 | 614 | 4.1% | 39 | 51 |
|  | `steady,patience=off` | 5.8 | 1.0 | 4.8 | 495 | 614 | 4.1% | 39 | 51 |
| ×10 | `steady,patience=0` | 12.4 | 5.8 | 6.5 | 360 | 600 | 5.6% | 40 | 51 |
|  | `steady,patience=60` | 12.1 | 5.8 | 6.3 | 420 | 600 | 5.3% | 40 | 51 |
|  | `steady` | 10.1 | 4.2 | 5.9 | 510 | 720 | 5.0% | 40 | 51 |
|  | `steady,patience=400` | 3.8 | 0.3 | 3.5 | 760 | 880 | 4.4% | 40 | 51 |
|  | `steady,patience=off` | 1.8 | 0.0 | 1.8 | 862 | 993 | 3.8% | 40 | 51 |

`patience=0` is the same as `tail=draft`: show the dictionary's draft the
moment a word is released. Waiting instead removes about four rewrites in ten
when the model is fast, because the draft is never shown where the model
would change it. The wait costs the model's answer time, a few tens of
milliseconds on the reference machine.

How long to wait is a trade between two machines. On a fast one any patience
above the answer time gives the same result. On a slow one the patience is
paid on every word (the "first shown" column) and buys nothing unless it is
long enough for the answer; a patience long enough for a ×10 model (400 ms,
or `off`) makes text appear a quarter of a second later than it had to. 150
ms covers a model twice as slow as the reference fully and one four times as
slow in part. A longer patience would do better at ×4 and ×10 by these counts
(400 ms: 5.9 and 3.8 rewrites per 100 kana instead of 8.7 and 10.1) and no
worse at ×1. Its price is paid on the slow machine, where every word then
sits in kana that much longer after the key that released it. 150 ms is a
judgement about that, not a measured optimum.

| Model cost | Policy | Rewrites | on key | late | First shown | Wrong | Kana waiting | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady` | 5.6 | 1.0 | 4.6 | 377 | 3.9% | 6.8% | 50 |
|  | `steady,tail=draft` | 9.9 | 1.4 | 8.5 | 350 | 4.1% | 6.2% | 50 |
|  | `steady,tail=draft,keep-last=on` | 8.5 | 1.0 | 7.5 | 308 | 4.1% | 6.1% | 50 |
|  | `steady,keep-last=on` | 8.2 | 1.0 | 7.2 | 308 | 4.1% | 6.1% | 50 |
|  | `steady,tail=confident:500` | 8.0 | 1.2 | 6.8 | 350 | 4.0% | 6.3% | 50 |
|  | `steady,tail=confident:1500` | 6.0 | 1.0 | 5.0 | 360 | 3.9% | 6.6% | 50 |
|  | `steady,tail=confident:6000` | 5.6 | 1.0 | 4.6 | 377 | 3.9% | 6.7% | 50 |
| ×10 | `steady` | 10.1 | 4.2 | 5.9 | 510 | 5.0% | 9.3% | 51 |
|  | `steady,tail=draft` | 12.4 | 5.8 | 6.5 | 360 | 5.6% | 6.9% | 51 |
|  | `steady,tail=draft,keep-last=on` | 11.0 | 3.6 | 7.4 | 360 | 5.8% | 7.4% | 51 |
|  | `steady,keep-last=on` | 8.8 | 2.2 | 6.5 | 510 | 5.3% | 9.3% | 51 |
|  | `steady,tail=confident:500` | 11.3 | 4.9 | 6.4 | 390 | 5.3% | 7.6% | 51 |
|  | `steady,tail=confident:1500` | 10.7 | 4.4 | 6.2 | 480 | 5.1% | 8.3% | 51 |
|  | `steady,tail=confident:6000` | 10.1 | 4.2 | 5.9 | 510 | 5.0% | 9.2% | 51 |

* `keep-last=on` (keep the word the last verification ended with, if the
  draft still ends a word there) helps a policy that shows drafts
  (`tail=draft`: fewer rewrites) and hurts one that waits for a fast model
  (`steady` at ×1: more), because it shows the model's reading of a shorter
  sentence where waiting a few tens of milliseconds would have shown its
  reading of the current one. With a slow model it helps `steady` a little as
  well. It is on in `eager` only.
* `tail=confident:<margin>` shows the draft only where the dictionary is sure
  of it. It lands between the two ends as expected, but never at a better
  place than either: with a wide margin it is `tail=kana`, with a narrow one
  `tail=draft`. The dictionary's cost margin is a weak predictor of what the
  model will change. Kept as a setting, used by no preset.

### What is frozen (`window`, `freeze-after`, `freeze-verified`)

| Model cost | Policy | Rewrites | far | Reach | Reach p95 | Wrong | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady` | 5.6 | 0.11 | 3.5 | 6 | 3.9% | 50 |
|  | `steady,window=off` | 5.7 | 0.23 | 3.8 | 9 | 4.0% | 49 |
|  | `steady,window=20` | 5.6 | 0.11 | 3.5 | 6 | 3.9% | 50 |
|  | `steady,window=8` | 5.4 | 0.00 | 3.3 | 6 | 3.9% | 50 |
|  | `steady,window=5` | 5.2 | 0.00 | 3.3 | 6 | 4.1% | 47 |
|  | `steady,window=3` | 4.2 | 0.00 | 2.8 | 4 | 10.7% | 28 |
|  | `steady,freeze-after=1000` | 5.4 | 0.00 | 3.3 | 6 | 3.9% | 50 |
|  | `steady,freeze-after=500` | 5.1 | 0.00 | 3.1 | 5 | 5.3% | 46 |
|  | `steady,freeze-verified=on` | 0.0 | 0.00 | 0.0 | 0 | 15.4% | 13 |
|  | `steady,window=8,freeze-unverified=on` | 5.4 | 0.00 | 3.3 | 6 | 3.9% | 50 |
| ×10 | `steady` | 10.1 | 0.11 | 3.8 | 8 | 5.0% | 51 |
|  | `steady,window=off` | 10.5 | 0.57 | 4.4 | 10 | 5.4% | 49 |
|  | `steady,window=20` | 10.2 | 0.23 | 3.9 | 8 | 5.0% | 51 |
|  | `steady,window=8` | 9.7 | 0.06 | 3.7 | 7 | 5.9% | 47 |
|  | `steady,window=5` | 9.5 | 0.06 | 3.5 | 6 | 11.2% | 31 |
|  | `steady,window=3` | 10.3 | 0.06 | 3.5 | 7 | 11.6% | 18 |
|  | `steady,freeze-after=1000` | 9.8 | 0.11 | 3.7 | 7 | 6.8% | 45 |
|  | `steady,freeze-after=500` | 10.0 | 0.11 | 3.5 | 7 | 10.6% | 28 |
|  | `steady,freeze-verified=on` | 9.9 | 0.00 | 3.5 | 7 | 11.0% | 17 |
|  | `steady,window=8,freeze-unverified=on` | 9.6 | 0.00 | 3.6 | 7 | 5.9% | 47 |

* **Freezing verified words at once (`freeze-verified=on`) is ruinous.** The
  model reads `きょうはいい` differently once `てんき` follows, and the later reading
  is the one that matches the whole-sentence result. A word frozen after one
  more word of context is wrong often enough that only 13 of 60 sentences
  come out right. The rewrites that `steady` still makes are, for the most
  part, the engine getting the text right.
* A **window** is safe when it is wide. With 12 kana or more behind the
  cursor nothing is lost; narrower windows freeze text the model would still
  have corrected (`window=5` and `window=3` at ×1, already `window=8` at ×10,
  where the model's answers are for text several keys old). The window's use
  is to bound how far back a rewrite can reach, which matters when results
  are late: without it (`window=off`) the far rewrites go up.
* **Freezing by time** (`freeze-after`) is the same idea in the wrong unit:
  what a word needs before it can be frozen is the context that follows it
  and the model's answer about that, and how long those take depends on the
  typist and the machine. One second is harmless at ×1 and costs six
  sentences at ×10; half a second costs sentences at both.
* `freeze-unverified=on` changes nothing at these speeds: by the time text is
  a window behind the cursor it has been verified. It matters only without a
  model, where nothing is ever verified and nothing would freeze; there the
  dictionary's draft does not reach far back anyway.

### Late results (`stale`, `interrupt`)

| Model cost | Policy | Rewrites | far | Reach | Wrong | Right at Enter | Right, settled | Model busy | Key to result | Passes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady` | 5.6 | 0.11 | 3.5 | 3.9% | 50 | 50 | 17% | 31 | 1.38 |
|  | `steady,interrupt=on` | 5.5 | 0.11 | 3.4 | 3.9% | 50 | 50 | 17% | 31 | 1.38 |
|  | `steady,stale=drop` | 5.5 | 0.11 | 3.4 | 3.9% | 50 | 50 | 17% | 31 | 1.38 |
|  | `steady,interrupt=on,stale=drop` | 5.5 | 0.11 | 3.4 | 3.9% | 50 | 50 | 17% | 31 | 1.38 |
| ×4 | `steady` | 8.7 | 0.11 | 3.5 | 4.2% | 39 | 51 | 65% | 118 | 1.32 |
|  | `steady,interrupt=on` | 6.2 | 0.11 | 3.3 | 4.1% | 40 | 51 | 62% | 118 | 1.11 |
|  | `steady,stale=drop` | 6.2 | 0.11 | 3.4 | 4.1% | 40 | 51 | 65% | 118 | 1.32 |
|  | `steady,interrupt=on,stale=drop` | 6.2 | 0.11 | 3.3 | 4.1% | 40 | 51 | 62% | 118 | 1.11 |
| ×10 | `steady` | 10.1 | 0.11 | 3.8 | 5.0% | 40 | 51 | 105% | 206 | 0.85 |
|  | `steady,interrupt=on` | 7.5 | 1.26 | 6.1 | 7.4% | 33 | 47 | 109% | 206 | 0.27 |
|  | `steady,stale=drop` | 6.6 | 1.03 | 6.1 | 7.1% | 32 | 50 | 105% | 206 | 0.85 |
|  | `steady,interrupt=on,stale=drop` | 7.5 | 1.26 | 6.1 | 7.4% | 33 | 47 | 109% | 206 | 0.27 |

With a fast model these do nothing: every result arrives before the next key.
At ×10 they decide whether the model is of any use while the user types.
Interrupting on every key, or dropping results for readings that have since
grown, starves the display: fewer rewrites, but only because less is
corrected until the user stops, and then far back (the "far" and "reach"
columns), with more wrong text on screen meanwhile and fewer sentences right
at Enter. Queueing and salvaging keep a trickle of corrections close behind
the cursor.

In between, at ×4, the choice is not free: results arrive about one key late,
and using them (`stale=salvage`) shows a word as the model read the sentence
one key ago, which the next result sometimes changes: 8.7 rewrites per 100
kana against 6.2 when late results are dropped, with the same text at the
end. The default takes the setting that fails gently on a slow machine over
the one that is slightly better on a middling one.

### The time budget (`budget`)

| Model cost | Policy | Rewrites | far | First shown | Wrong | Right at Enter | Right, settled | Key to result | Passes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady,budget=off` | 5.6 | 0.11 | 377 | 3.9% | 50 | 50 | 31 | 1.38 |
|  | `steady,budget=50` | 5.8 | 0.11 | 377 | 3.9% | 50 | 50 | 32 | 1.40 |
|  | `steady` | 5.6 | 0.11 | 377 | 3.9% | 50 | 50 | 31 | 1.38 |
|  | `steady,budget=300` | 5.6 | 0.11 | 377 | 3.9% | 50 | 50 | 31 | 1.38 |
|  | `steady,budget=1000` | 5.6 | 0.11 | 377 | 3.9% | 50 | 50 | 31 | 1.38 |
| ×4 | `steady,budget=off` | 8.5 | 0.11 | 470 | 4.2% | 39 | 50 | 114 | 1.35 |
|  | `steady,budget=50` | 6.5 | 0.11 | 431 | 4.3% | 41 | 49 | 110 | 1.26 |
|  | `steady` | 8.7 | 0.11 | 450 | 4.2% | 39 | 51 | 118 | 1.32 |
|  | `steady,budget=300` | 8.5 | 0.11 | 470 | 4.2% | 39 | 50 | 114 | 1.34 |
|  | `steady,budget=1000` | 8.5 | 0.11 | 470 | 4.2% | 39 | 50 | 114 | 1.35 |
| ×10 | `steady,budget=off` | 10.3 | 0.23 | 510 | 6.0% | 38 | 49 | 210 | 0.93 |
|  | `steady,budget=50` | 9.6 | 0.17 | 510 | 4.6% | 40 | 49 | 206 | 0.83 |
|  | `steady` | 10.1 | 0.11 | 510 | 5.0% | 40 | 51 | 206 | 0.85 |
|  | `steady,budget=300` | 9.6 | 0.06 | 510 | 6.1% | 37 | 50 | 210 | 0.88 |
|  | `steady,budget=1000` | 10.3 | 0.23 | 510 | 6.0% | 38 | 49 | 210 | 0.93 |

For sentences typed at a human pace the budget does nothing when the model is
fast (no request comes near it) and little that is systematic when it is
slow: the rows differ by a rewrite or two per 100 kana and a sentence or two,
in no consistent direction. 150 ms is the default because it is the length of
the patience, so that a word shown as a draft has its correction on the way;
these numbers neither support nor contradict it.

A whole sentence arriving at once (pasted, or dictated; here 1 ms per key) is
where one request can run long:

| Model cost | Policy | First shown | Final form | Wrong | Right, settled | Key to result | Passes |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady,budget=off` | 97 | 96 | 0.5% | 45 | 82 | 0.16 |
|  | `steady,budget=50` | 92 | 91 | 0.5% | 46 | 84 | 0.15 |
|  | `steady` | 97 | 96 | 0.5% | 45 | 82 | 0.16 |
|  | `steady,budget=300` | 97 | 96 | 0.5% | 45 | 82 | 0.16 |
|  | `steady,budget=off,interrupt=on` | 152 | 152 | 0.0% | 48 | 83 | 0.07 |
| ×4 | `steady,budget=off` | 155 | 155 | 0.0% | 47 | 369 | 0.12 |
|  | `steady,budget=50` | 155 | 155 | 0.0% | 47 | 378 | 0.11 |
|  | `steady` | 155 | 155 | 0.0% | 48 | 375 | 0.12 |
|  | `steady,budget=300` | 155 | 155 | 0.0% | 49 | 418 | 0.12 |
|  | `steady,budget=off,interrupt=on` | 155 | 155 | 0.0% | 48 | 334 | 0.07 |
| ×10 | `steady,budget=off` | 155 | 155 | 0.0% | 48 | 973 | 0.11 |
|  | `steady,budget=50` | 155 | 155 | 0.0% | 47 | 1016 | 0.11 |
|  | `steady` | 155 | 155 | 0.0% | 49 | 1018 | 0.11 |
|  | `steady,budget=300` | 155 | 155 | 0.0% | 48 | 1010 | 0.11 |
|  | `steady,budget=off,interrupt=on` | 155 | 155 | 0.0% | 48 | 834 | 0.07 |

On these 60 sentences (29 kana on average) the budget makes no visible
difference either; the long requests that motivated it (seconds for the
longest sentences of the KNB dev set) are not in this sample. The budget is
kept as the guarantee that one request never holds the lane for longer than
150 ms; that it improves what is displayed is not shown here.

The table shows something else: fed at 1 ms per key, 45 of the 60 sentences
end right at ×1, against 50 typed at 120 ms and 48 converted whole. The
reading grows many kana between two results, and what the model said about a
fragment is carried into the final text. A frontend that receives a whole
sentence at once should hand it over as one event, not as a burst of keys.

### The smaller settings (`settle`, `min`, `pause`)

| Model cost | Policy | Rewrites | on key | late | First shown | Kana waiting | Unseen | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| ×1 | `steady` | 5.6 | 1.0 | 4.6 | 377 | 6.8% | 19 | 50 |
|  | `steady,settle=1` | 5.5 | 1.0 | 4.5 | 380 | 6.9% | 19 | 50 |
|  | `steady,settle=2` | 4.9 | 0.9 | 4.0 | 507 | 9.3% | 29 | 50 |
|  | `steady,settle=3` | 0.9 | 0.1 | 0.8 | 840 | 14.2% | 38 | 50 |
|  | `steady,min=1` | 5.6 | 1.0 | 4.6 | 377 | 6.8% | 19 | 50 |
|  | `steady,min=3` | 5.6 | 1.0 | 4.6 | 378 | 6.8% | 19 | 50 |
|  | `steady,pause=200` | 5.6 | 1.0 | 4.6 | 377 | 6.8% | 19 | 50 |
|  | `steady,pause=1000` | 5.6 | 1.0 | 4.6 | 380 | 6.8% | 19 | 50 |
| ×10 | `steady` | 10.1 | 4.2 | 5.9 | 510 | 9.3% | 29 | 51 |
|  | `steady,settle=1` | 9.6 | 3.8 | 5.8 | 510 | 9.6% | 30 | 51 |
|  | `steady,settle=2` | 4.4 | 0.5 | 3.9 | 832 | 13.9% | 41 | 51 |
|  | `steady,settle=3` | 2.9 | 0.2 | 2.6 | 990 | 16.9% | 49 | 51 |
|  | `steady,min=1` | 10.1 | 4.2 | 5.9 | 510 | 9.3% | 29 | 51 |
|  | `steady,min=3` | 9.9 | 4.1 | 5.8 | 510 | 9.3% | 29 | 51 |
|  | `steady,pause=200` | 10.1 | 4.2 | 6.0 | 510 | 9.3% | 29 | 51 |
|  | `steady,pause=1000` | 9.9 | 4.2 | 5.7 | 510 | 9.3% | 29 | 51 |

`settle` is a second way to hold text back: a word is shown only after its
boundaries have stood while that many more kana were typed. It catches what
`hold` does not, the fragments of a half-typed word (`へい|め` on the way to
`へいめん`, where `へい` is no longer the last word and gets converted to `兵`). It
buys fewer rewrites for more delay at about the same rate as `hold` does;
`settle=3` is close to `calm`. Without a model, where every word shown is the
dictionary's draft, it does more:

| Pace | Policy | Rewrites | on key | late | Reach | First shown | Kana waiting | Right, settled |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 120 ms per key | `steady` | 5.8 | 5.8 | 0.0 | 2.7 | 360 | 7.2% | 30 |
|  | `eager` | 28.9 | 28.9 | 0.0 | 1.6 | 0 | 2.3% | 30 |
|  | `calm` | 0.6 | 0.6 | 0.0 | 4.8 | 720 | 14.0% | 30 |
|  | `steady,settle=1` | 5.2 | 5.2 | 0.0 | 2.7 | 360 | 7.4% | 30 |
|  | `steady,settle=2` | 1.0 | 1.0 | 0.0 | 3.8 | 600 | 12.3% | 30 |
|  | `steady,window=8,freeze-unverified=on` | 5.8 | 5.8 | 0.0 | 2.7 | 360 | 7.2% | 30 |
| bursts | `steady` | 6.1 | 6.1 | 0.0 | 2.7 | 280 | 6.2% | 30 |
|  | `eager` | 28.9 | 28.9 | 0.0 | 1.6 | 0 | 2.2% | 30 |
|  | `calm` | 1.3 | 1.3 | 0.0 | 3.5 | 661 | 11.9% | 30 |
|  | `steady,settle=1` | 5.4 | 5.4 | 0.0 | 2.6 | 286 | 6.5% | 30 |
|  | `steady,settle=2` | 1.7 | 1.7 | 0.0 | 3.2 | 560 | 10.5% | 30 |
|  | `steady,window=8,freeze-unverified=on` | 6.1 | 6.1 | 0.0 | 2.7 | 280 | 6.2% | 30 |

`steady` keeps `settle=0`: with a fast model the first step (`settle=1`)
changes nothing and the second costs a third more delay for a small gain.
With a slow model `settle=2` does what a longer patience does, by other
means: fewer than half the rewrites at ×10, for a third of a second more
delay. `min=2` and `pause=350` are defaults by judgement, not by measurement:
these sentences contain no one-kana compositions, and what a pause means to a
typist is not something a simulation knows.

## The neural lane's heuristics

The neural lane came with three rules that had not been measured. Each can
now be switched (`VerifyOptions::rollback`, `::settled_kana`, `::carry`;
`--no-rollback`, `--settled-kana`, `--no-carry` on the command line) and
was switched off in turn. Both sets of 60 sentences, 120 ms per key, model cost
×1 (the workflow prints ×4 as well); "whole" is the same lane given each
sentence at once, "same" the sentences where typing ended with that text,
"passes" the forward passes per kana typed.

| Text | Lane | Policy | Rewrites | Right, settled | Whole | Same | Passes |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| AJIMEE | as shipped | `steady` | 5.6 | 50 | 48 | 53 | 1.38 |
|  |  | `eager` | 43.7 | 50 | 48 | 53 | 1.38 |
|  |  | `raw` | 96.7 | 49 | 48 | 52 | 1.38 |
|  | `--no-rollback` | `steady` | 5.1 | 51 | 49 | 54 | 1.35 |
|  |  | `eager` | 42.7 | 51 | 49 | 54 | 1.35 |
|  |  | `raw` | 97.7 | 49 | 49 | 53 | 1.35 |
|  | `--settled-kana never` | `steady` | 5.6 | 50 | 48 | 53 | 1.38 |
|  |  | `eager` | 43.7 | 50 | 48 | 53 | 1.38 |
|  |  | `raw` | 96.7 | 49 | 48 | 52 | 1.38 |
|  | `--settled-kana 0` | `steady` | 4.5 | 34 | 48 | 39 | 1.37 |
|  |  | `eager` | 43.7 | 34 | 48 | 39 | 1.37 |
|  |  | `raw` | 110.8 | 34 | 48 | 38 | 1.38 |
|  | `--no-carry` | `steady` | 6.3 | 50 | 48 | 56 | 1.53 |
|  |  | `eager` | 44.0 | 50 | 48 | 56 | 1.53 |
|  |  | `raw` | 85.2 | 47 | 48 | 59 | 1.76 |
| KNB | as shipped | `steady` | 2.9 | 35 | 34 | 48 | 1.24 |
|  |  | `eager` | 31.3 | 35 | 34 | 48 | 1.24 |
|  |  | `raw` | 93.9 | 36 | 34 | 49 | 1.25 |
|  | `--no-rollback` | `steady` | 2.6 | 35 | 34 | 48 | 1.24 |
|  |  | `eager` | 31.1 | 35 | 34 | 48 | 1.24 |
|  |  | `raw` | 94.0 | 36 | 34 | 48 | 1.24 |
|  | `--settled-kana never` | `steady` | 2.9 | 35 | 34 | 48 | 1.24 |
|  |  | `eager` | 31.3 | 35 | 34 | 48 | 1.24 |
|  |  | `raw` | 93.9 | 36 | 34 | 49 | 1.25 |
|  | `--settled-kana 0` | `steady` | 2.4 | 30 | 34 | 40 | 1.24 |
|  |  | `eager` | 31.1 | 30 | 34 | 40 | 1.24 |
|  |  | `raw` | 100.9 | 31 | 34 | 42 | 1.25 |
|  | `--no-carry` | `steady` | 3.9 | 36 | 34 | 55 | 1.35 |
|  |  | `eager` | 32.6 | 36 | 34 | 55 | 1.35 |
|  |  | `raw` | 80.0 | 34 | 34 | 60 | 1.62 |

**The carried prefix: keep.** Starting each request from the words the last
one confirmed, instead of from the dictionary's draft, saves a tenth of the
model's work (1.38 forward passes per kana instead of 1.53 on AJIMEE-Bench,
1.24 instead of 1.35 on the KNB sample) and some rewrites under the policies
that keep their drafts to the verified words (`steady`: 5.6 instead of 6.3,
and 2.9 instead of 3.9). Accuracy does not separate the two: one sentence
either way under `steady` and `eager`, two in its favour under `raw` on each
set. Without it the settled text is more often identical to the
whole-sentence result (the "same" column), but not more often right.

**The dead-end rule: keep; it makes no measurable difference.** While typing,
switching it off changes one sentence of the 120, for the better
(AJIMEE-Bench: 51 right instead of 50; KNB: 35 either way). On whole
sentences of the KNB dev set (2,167 items, compared item by item) it also
changes one, for the worse: 1,243 right (57.4%) with the rule, 1,242 without
it; none fixed, one broken, exact sign test p = 1.0. The rule exists for a
specific ugly result (`4十五`, see [architecture.md](architecture.md#the-neural-lane), *Dead ends*) that a unit test reproduces,
costs nothing, and the aggregate cannot tell the two apart; it stays.

**"Settled after 12 kana": keep as it is; do not shorten it.** The rule
remembers a dead end for the following keys, but only if it lies 12 kana or
more behind the end of the reading. Never remembering any (`never`) gives the
same number in every column as the shipped 12, for every policy, on both sets
and at both model speeds: the memory saves nothing that can be measured here.
Remembering every dead end (`0`) is ruinous: 34 of the 60 AJIMEE sentences
right instead of 50, 30 of the 60 KNB sentences instead of 35. A wish that
cannot be granted now can often be granted one key later, when the word is
complete; remembering the refusal blocks it. So the distance is what makes
the memory safe, and the memory itself is unproven. It could be removed
without a measurable change; it is kept because it is inert as configured and
the lane is being wired into the host at the same time as this work.

**The carry stops before an objection left standing (since TSU-94).** A
request no longer starts from the words the last one confirmed past the
first word whose objection the loop did not follow (a margin of 1 or more,
`VerifyOptions::carry_stop`; `--carry-stop never` carries as before). That
word is most often one the user taught and the guard kept from the model:
carried, it stayed however the reading grew, and a sentence the user once
committed in kana kept its kana through every correction
([learning.md](learning.md#what-it-found)). With nothing learned, as here,
it changes almost nothing ([run
49858762962](https://github.com/tattsun/tsubame/actions/runs/49858762962),
on a Xeon Platinum 8573C, model cost ×1):

| Text | Lane | Policy | Rewrites | Right, settled | Whole | Same | Passes |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| AJIMEE | with the stop | `steady` | 5.8 | 50 | 48 | 53 | 1.36 |
|  |  | `eager` | 43.8 | 50 | 48 | 53 | 1.36 |
|  |  | `raw` | 97.5 | 49 | 48 | 53 | 1.36 |
|  | `--carry-stop never` | `steady` | 5.8 | 50 | 48 | 53 | 1.38 |
|  |  | `eager` | 43.8 | 50 | 48 | 53 | 1.38 |
|  |  | `raw` | 98.3 | 49 | 48 | 52 | 1.38 |
| KNB | with the stop | `steady` | 3.2 | 35 | 34 | 48 | 1.24 |
|  |  | `eager` | 31.4 | 35 | 34 | 48 | 1.24 |
|  |  | `raw` | 94.0 | 35 | 34 | 50 | 1.25 |
|  | `--carry-stop never` | `steady` | 3.2 | 35 | 34 | 48 | 1.24 |
|  |  | `eager` | 31.4 | 35 | 34 | 48 | 1.24 |
|  |  | `raw` | 94.0 | 36 | 34 | 49 | 1.25 |

The same sentences are right under `steady` and `eager` on both sets, one
fewer under `raw` on KNB, and the lane does a little less work on
AJIMEE-Bench (1.36 forward passes per kana instead of 1.38). The rows of
the table above are from earlier runs on other processors, so compare
within this one.

## The final text

The task of a display policy is to change when text appears, not what the
engine concludes. Three checks:

* **Settled text.** With the default the text on screen once all results are
  in is right for 50 of the 60 AJIMEE sentences and 35 of the 60 KNB
  sentences; the engine given each whole sentence at once gets 48 and 34. The
  other presets are within one sentence of that. Typing is not worse than
  converting whole, and on these samples slightly better; the differences are
  one or two sentences, which is noise. The settled text is identical to the
  whole-sentence result in 53 and 48 of 60: the two disagree in a tenth to a
  fifth of the sentences without either being right more often.
* **Text at Enter.** If Enter converts what is still kana and commits (see
  below), a typist who presses it one key interval after the last key gets
  the settled text whenever the model has answered by then: nearly always at
  ×1, less with a slower model (the "right at Enter" column above).
* **Freezing** is the main thing a policy can do that costs accuracy, and the
  default freezes only what is 12 kana back, which costs nothing here. The
  other is throwing results away on a slow machine (`interrupt=on` with
  `stale=drop`), which the default does not do.

## What the simulation cannot show

* **Whether a rewrite is disturbing.** The count treats every rewrite alike.
  A word changing two characters behind the cursor while the eyes are on it
  is not the same as one changing at the start of the line; a change from
  `今日` to `京` is not the same as one from `今日は` to `教派`. The "far" column and
  the reach are crude stand-ins.
* **Whether kana that waits is disturbing.** `steady` shows the last word in
  kana until the next begins. Typists used to seeing kanji appear under their
  fingers may find that worse than a rewrite. The simulation measures the
  delay; it cannot weigh it against the rewrites.
* **Real typing.** The exact typist never makes a mistake; the editing
  typist makes one kind (a wrong vowel), fixes it in one of two scripted
  ways, and chooses from the candidates only where a word is plainly wrong,
  always picking the reference, after fixed delays. Both type at a constant
  pace or in a simple pattern of bursts. Real pauses fall where the typist
  thinks, which is where held-back words would convert; real mistakes are
  of many kinds, and real people move the caret for other reasons.
* **Real model timing.** The model's cost is a formula fitted to one kind of
  machine. It has no variance, no competition for the CPU from the
  application being typed into, no thermal throttling, no cold start. The ×N
  rows are meant to cover that range, not to predict a machine.
* **Reading.** Whether the user is reading the composition at all while
  typing, and where, decides how much any of this matters.
* **Anybody's hands.** Nobody has typed with this. Every statement here
  about what a typist sees comes from counts and from display traces read
  by the AI model that wrote the component, not from a person at a
  keyboard. Typing through the host replays the simulated typists' actions
  against the real host in real time; it is not a person either.
* **Sample size.** 60 sentences per set. Differences of one or two sentences
  in the "right" columns are noise; the rewrite counts are over 1,746 kana
  and steadier, but have no intervals.

## What is wrong with this approach

* **The default trades a visible delay for stability, on the strength of a
  count.** The recommendation of `steady` over `eager` rests on the judgement
  that eight times fewer rewrites are worth a word's delay. Nothing here
  measures that judgement. It should be settled by people typing, with the
  three presets side by side.
* **Enter.** Holding back the word at the cursor means that a user who types
  a word and presses Enter at once has not seen it converted (19 of the 60
  AJIMEE sentences, which mostly do not end in punctuation; 1 of the 60 KNB
  sentences, which do). The options are: commit the kana (what is on screen
  is what is committed, and the last word is often not what was wanted);
  convert and commit on one press (`Live::flush`, then commit: the user gets
  text they did not see); or convert on the first press and commit on the
  second when the first changed something. The component supports all three
  and the simulation reports the second. The third is the classic behaviour
  and probably the right default; it is a frontend decision that this work
  did not make. The owner made it later (TSU-60): `twice` is the default
  of `live.enter`.
* **The pause follows the typist, coarsely.** It is 2.5 times the median
  gap between keys, never under 350 ms. One number for all of a person's
  typing; a typist who is fast in bursts and slow in between gets the
  median's pause. The factor was not tuned on anybody's typing.
* **Words are the dictionary's words.** "The word at the cursor" is a segment
  of the lattice path, which for a half-typed word is often a fragment: `へいめ`
  is `へい|め`, so `へい` is released and shown as `兵` one key before `平面`
  replaces it (the example above has it). Part of the rewrites `steady` still
  makes are of this kind. `settle` addresses it at the price of delay; a hold
  by phrase (bunsetsu) rather than by word might do better, and the core has
  no such segmentation for a half-typed reading yet.
* **Patience follows the machine, within limits.** The host waits for the
  model as long as nine answers in ten need, between 75 and 600 ms. A model
  slower than that still has its draft shown first; one that is slow only
  sometimes (a busy machine) moves the 90th percentile and so the wait of
  every word. `stale` is still one setting: salvaging is right for a slow
  machine and slightly wrong for a middling one.
* **A burst is recognised by timing alone.** Keys less than 15 ms apart.
  A fast typist's rollover can produce two such gaps (a burst needs three
  keys); keys that queued up behind a slow application produce bursts that
  are typing. Either way the text waits a little longer to convert, which
  is the price measured below.
* **"Verified" means "the model did not object", once.** A verified word is
  displayed as such although the model may object to it after the next word.
  The states are honest about where text came from, not about how likely it
  is to change; a frontend that styles verified text as final would mislead.
* **The model is asked on every key regardless of what is shown.** With
  `hold=1` the verification of a half-typed word is mostly discarded. Asking
  only at word boundaries would save most of the work; it was not tried,
  because the request for key *k* is what makes the answer for the word
  before it arrive in time.

## Unsure phrases

Since TSU-77 a phrase that the model nearly wrote another way gets a faint
mark while it is shown: a dashed underline in the application's colour
([windows-frontend.md](windows-frontend.md#live-conversion)). Ctrl+.
goes to the next marked phrase with its candidates open, what is shown
selected and the model's alternative right after it. Most sentences have
no mark. The setting `live.unsure` switches the marks off; it is on by
default. The measurements and choices below were made by the AI model
that built the feature, on the dev half of the KNB set; the held-out half
was not run.

**Where a mark comes from.** The model scores every token of the draft. An
objection whose margin is under `VerifyOptions::min_margin` (1.0) is not
followed: the model would have written something else, by too little to
change the text. Such a near-tie on the final draft is a doubt
(`Verified::doubts`, `DoubtOptions`). It is marked when its margin is 0.6
or more. Never doubted: what the user taught or registered (the objections
the loop keeps for that reason), the locked text, and a phrase the user
decided. The marks come only from the model: none in secure input or
private mode, none in a sandboxed application (it has no live
conversion), none while the lane is off or has not answered.

Three possible sources were considered:

* **Near-ties** (above): marked.
* **Objections the loop could not follow** (the model wanted a word the
  lattice cannot spell, or a constraint was taken back): measured and not
  marked. Only 12.1% of the phrases they cover are wrong, which is not
  much more than the 8.8% of all phrases.
* **Close agreements** (the model agrees, but its second choice is close):
  not built. They need the scorer to report a second figure, a change of
  the inference process's wire format, and the near-ties alone already
  give about as many marks as the owner wanted. They were not measured.

**The threshold.** `bench accuracy --neural` reports, for every threshold,
how many phrases would be marked and how many of those are wrong against
the reference (`--summary` still prints it; [benchmarks.md](benchmarks.md#accuracy-with-the-neural-lane)).
KNB dev in CI's `neural lane (ubuntu-latest)` job (AMD EPYC 7763), 2,167
sentences, 16,109 phrases of which 1,415 (8.8%) are wrong; "unmarked
wrong" is the error rate of the phrases without a mark, "one key fixes"
the sentences that become right by taking the alternative at a mark:

| Near-ties marked | Marks per 100 sentences | Sentences marked | Marked phrases wrong | Wrong phrases marked | Unmarked wrong | Right sentences marked | One key fixes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| all (margin 0 or more) | 22.6 | 18.8% | 44.0% | 15.3% | 7.7% | 9.3% | 73 |
| 0.4 or more | 13.0 | 11.0% | 45.7% | 9.0% | 8.1% | 4.7% | 48 |
| 0.5 or more | 10.6 | 9.4% | 45.7% | 7.4% | 8.2% | 4.1% | 42 |
| **0.6 or more (shipped)** | **8.4** | **7.5%** | **43.6%** | **5.6%** | **8.4%** | **3.2%** | **30** |
| 0.7 or more | 5.8 | 5.4% | 42.1% | 3.7% | 8.5% | 2.5% | 20 |
| 0.8 or more | 3.4 | 3.1% | 45.2% | 2.3% | 8.6% | 0.9% | 13 |
| 0.6 or more, spellings left out | 4.1 | 3.5% | 33.7% | 2.1% | 8.6% | 1.6% | 10 |
| objections the loop could not follow | 20.4 | 3.0% | 12.1% | 2.5% | 8.7% | 1.8% | 0 |

The owner asked for marks on by default if they stay under about one in
ten sentences and are worth looking at. A marked phrase is wrong 42 to
46% of the time at every threshold from 0.4 up, and an unmarked one about
one time in twelve: at 0.6, a marked phrase is wrong 5.2 times as often
as an unmarked one. The precision hardly changes with the threshold; the
number of marks does. 0.6 is the lowest threshold under the limit with
room to spare: 8.4 marks per 100 sentences, on 7.5% of the sentences, and
about 1 right sentence in 30 carries a mark it did not need. With 181 marks the
share that is wrong is known to about ±7 points, so the thresholds from
0.4 up cannot be told apart by it. The recall is low on purpose: 94% of
the wrong phrases have no mark, most of them because the model was sure
of a wrong answer.

**Spellings.** Many near-ties are two spellings of one word, one of them
the reading in kana (`時`/`とき`, `綺麗`/`きれい`). TSU-76 (writing habits)
was not adopted, so nothing removes them first. They are marked: leaving
them out halves the marks (4.1 per 100 sentences) and lowers the share of
marked phrases that are wrong from 43.6% to 33.7%, and the sentences one
key fixes from 30 to 10. "Wrong" means "not what this author wrote": for a
spelling, the mark says the model could have gone either way, which a
writer with a habit of their own can settle with one key.

**Marks wait for a pause.** The reading comes first in the model's prompt,
so every key changes the margins of the whole draft, also of the words
already typed. Shown as each result came, marks appeared and went away
under text that did not change. The rule now: a complete verification of
the reading as it is puts its marks in place when the user pauses
(`pause`) or presses Enter; while the user types, the marks shown stay as
long as their words do, and a key drops what the last result said about
the words still in play. Text that freezes while the user types keeps the
model's last marks on it (the model does not read locked text again) and
shows them at the next pause. `bench typing` counts it. The live study
(`live-study.yml`) on 60 KNB sentences, `steady`, one key every 120 ms;
the two rules not shipped were measured on branches of their own
(`experiment-unsure-marks-at-once-not-adopted`,
`experiment-unsure-marks-pause-only-not-adopted`):

| Marks | Model cost | Shown per 100 keys | Taken away while their text stayed | Gone with their text | Marks per 100 sentences at the end |
| --- | --- | ---: | ---: | ---: | ---: |
| shown as each result came | ×1 | 0.82 | 0.28 | 0.45 | 5.0 |
|  | ×4 | 0.45 | 0.23 | 0.11 | 6.7 |
| at a pause only | ×1 | 0.08 | 0 | 0 | 5.0 |
|  | ×4 | 0.08 | 0 | 0 | 5.0 |
| **at a pause, frozen text keeping its last marks (shipped)** | ×1 | **0.08** | **0** | **0** | **5.0** |
|  | ×4 | **0.11** | **0** | **0** | **6.7** |

Shown at once (×1), nine in ten of the marks that appeared were gone
again before the end: a third while their text stood, the rest with
their text. With the rule none went away, and the typist ends with as
many marks as when they are shown at once. At ×4 the model answers later
and more text has frozen when the user stops: without the frozen text's
marks, one of them is lost. The settled text is
the same in every row (marks do not change text). On the 60 AJIMEE-Bench
sentences the shipped rule ends with 1.7 marks per 100 sentences at
every pace the study types (60, 120 and 250 ms per key), with none taken
away. A typist who pauses in the middle of a sentence (`bursty`) sees
the marks at each pause, and a later pause can take one back: 0.03 per
100 keys, one mark in the 60 sentences.

**What is not known.** Whether the marks help anybody: nobody has typed
with them. The probe photographs how the mark looks in a few programs
([windows-frontend.md](windows-frontend.md#what-has-been-verified)): Edge,
Notepad and a plain edit control show the dashed line; a rich edit
control draws it like the dotted one, so the mark is lost there. The
figures are for one corpus of
blog text; on the AJIMEE-Bench sentences the model hesitates less. CI
fails if the marks on KNB dev go over 12 per 100 sentences or the marked
phrases that are wrong fall under 35% ([ci.md](ci.md)).

## Changed phrases

Since TSU-86 a phrase that the language model wrote differently from the
dictionary's draft is underlined in blue while it is shown. In the
candidate list of such a phrase, the model's spelling has a ✦ at the end
of its row ([windows-frontend.md](windows-frontend.md#live-conversion)).
Before, nothing on screen said whether the model did anything. Unlike the
doubts, this mark says what the model did: the text over the line is the
model's. No setting switches it off. It was designed and checked by the
AI model that built the feature; nobody has typed with it.

**What counts as changed.** The verifier (`Verified::changes` in
`tsubame-neural`) compares its result with the dictionary's own
conversion of the same reading, under the same locked text. It walks both
along their word boundaries. A stretch between two boundaries that both
have, written differently, is one change: 今日は良い転機 against
今日は良い天気 is a change on 転機. Only what the model read and confirmed,
after the locked text, is reported, so a result cut short by its time
limit reports the words it confirmed. `Live` keeps the changes as it keeps
the doubts, laid over the reading, and marks a piece while its words are
displayed as the verification wrote them (`Piece::model_changed`). The
line therefore goes away when the user types inside the phrase, chooses
another candidate for it, or commits. Text that freezes keeps its line:
the model does not read locked text again, so its last answer stands. A
phrase the user chose is a manual piece and never has the line. Nor does
anything the model was not asked about: secure input, private mode,
sandboxed and elevated applications (live conversion is off there), and a
lane that is off or has not answered.

**No waiting for a pause.** The doubts wait for a pause because their
margins move with every key while the text stays the same. A change comes
with its text: the line appears in the display that shows the model's
words and goes away with them. `bench typing --trace` shows it, with `^`
after a changed piece and `~` after an unsure one. Here it is for
「とてもきれいな字ですね」, where the dictionary writes 地 (with the model CI
uses, one key every 120 ms; the times are the simulation's clock, not
measurements):

```
     1834 ms      とても きれい な (じ)
     2076 ms      とても きれい な 字^ (で)
     2544 ms      とても きれい な 字^ です (ね)
     2870 ms      とても きれい~ な 字^ です ね
```

**After Space.** The conversion keeps the line on a phrase while it shows
the model's text: a phrase made of a changed stretch keeps it, and a
phrase resized to other boundaries has it only if it still shows exactly
what the model wrote over its reading. In the list of such a phrase the
star stays on the model's text wherever it stands on the page while the
selection moves. Moving the selection away takes the line off the
phrase; moving it back to the model's text puts it back.

**How often.** `bench typing` counts the lines left when a sentence ends,
the sentences that have one, and how many of those settle right. In the
live study (`live-study.yml`) on this work's branch (run 49767228192,
Intel Xeon Platinum 8370C, four logical cores), `steady`, one key every
120 ms, 60 sentences of each corpus:

| Corpus | Lines per 100 sentences at the end | Sentences with a line | Of those, right at the end | All sentences right at the end |
| --- | ---: | ---: | ---: | ---: |
| AJIMEE-Bench | 76.7 | 32 | 25 | 50 |
| KNB dev | 65.0 | 26 | 9 | 35 |

The line is common: about every second sentence has one, where the doubts
leave 1.7 marks per 100 sentences of AJIMEE-Bench. A slower model (×4,
×10) and other paces (60 and 250 ms a key) give the same number of lines
within two. A line is no sign that the sentence is right: on KNB, 9 of the
26 sentences with a line settle right and 26 of the 34 without one. The
line says where the model acted, not whether it was right, and which
phrases are harder cannot be told from these counts. Whether the line
helps anybody is not known: nobody has typed with it.

## In the engine host

The host runs one `Live` per composition, next to the `Session` it reads, so
that every frontend shows the same thing (the macOS frontend will not be
Rust). The protocol is in [ipc-protocol.md](ipc-protocol.md#live-conversion-7);
in short:

* **One owner of the reading.** With `EDIT` the host keeps the whole reading
  and the caret in it (kana before the caret, the keys being composed there,
  kana after it). The frontend sends what the user did: keys, Backspace,
  Delete, a caret move, Enter (`FLUSH`). A key is `Live::typed` (after
  `Live::set_caret`), a caret move that changes nothing else is `Live::moved`.
* **What to show** comes back in the reply to every request (`DISPLAY`: the
  pieces with their state, the caret, the pending keys (a run of `w` is not
  among them: it is letters of the reading, `ｗｗ`, until the key after it
  decides; [romaji.md](romaji.md)), and the
  suggestions of [suggestions.md](suggestions.md) while the caret is at the
  end) and, between keys, is pushed when a result or a timer changed it. Every request of a live
  composition gets a new revision, and a pushed display is only ever sent
  after the reply that started its revision has been written, for the
  current revision: the frontend's rule "apply only the current revision"
  needs no exception.
* **The timer.** One thread of the host (`tsubame-live`) keeps the next
  `Step::wake` of every composition and calls `Live::tick` then; it is the
  only thread that pushes displays.
* **The lane.** Orders queue; a running verification is interrupted only if
  the policy asks (`interrupt`) or the composition ended. A result for an
  older revision is not dropped: it goes to `Live::verified`, which uses
  what still applies. The order's `locked` text and time budget go with the
  request. Verification is on while the lane is ready and the connection is
  not in secure input or private mode ([user-data.md](user-data.md#private-mode));
  otherwise the policy runs without a model.
* **Adapting.** The host measures the time from each order to its answer
  and the gaps between the keys of a composition, for all connections, and
  gives every new composition the policy adapted to them (`adapt`).
  `tsubame live status` and `LIVE_STATUS` show the values in use.
* **Space and candidates.** `CONVERTING` says the candidate list opened or
  closed (`Live::set_selecting`); `PHRASES` without fixed phrases splits the
  reading as it is displayed (`Session::phrases_spelled`), so that opening
  the list does not change what is on screen; `DECIDE` passes the phrases
  the user chose (`Live::decide`).
* **Enter.** The setting `live.enter` says what the frontend does while
  part of the text is still kana: convert it and show it, and commit on a
  second Enter (`twice`, the default since TSU-60; with nothing left in
  kana the first Enter commits), commit what is shown (`shown`, the
  default before), or convert and commit (`convert`). Converting is
  `FLUSH`. Why `twice`: Enter pressed right after the last key meets the
  word at the caret still in kana. The study of TSU-51 counted, for Enter
  one key interval after the last key on the 60 AJIMEE sentences with
  `steady`, 35 right as displayed against 50 with what was kana converted
  (model on; 19 against 30 without it): the *Correct* columns of
  [How it is measured](#how-it-is-measured). `twice` gets the higher
  figure without committing text the user has not seen, at the cost of a
  second Enter whenever something was still kana ([What is wrong with
  this approach](#what-is-wrong-with-this-approach), Enter).
* **Commit.** Committing exactly what was shown, with words still in kana
  that the policy would have converted, teaches the learner nothing
  ([learning.md](learning.md#with-the-neural-lane)).
* **Marks.** With `live.unsure` on and a frontend of protocol 10, the
  host asks the lane for its doubts, and the display marks the pieces
  `Live::unsure` gives ([Unsure phrases](#unsure-phrases)). The candidates
  of a phrase that holds one (`PHRASE_CANDIDATES`, the first page of
  `PHRASE_PAGE`) start with the model's alternative. A frontend of an
  older version gets no marks and the lists as before. With a frontend of
  protocol 11 the display also marks what the model changed
  ([Changed phrases](#changed-phrases)), whatever `live.unsure` says.
* **Reconversion** ([reconversion.md](reconversion.md)) is a conversion the
  user asked for by hand. It gives up a live composition under way, and
  the composition it makes is not live: no policy runs on it, nothing is
  pushed for it, and its commit is learned from as a reconversion. The
  host test `a_reconversion_is_not_live_and_nothing_rewrites_it` checks
  this; it holds because only `EDIT` starts a live composition.
* **The settings** are the user's, kept with the others
  ([user-data.md](user-data.md#settings)): `live` (on by default since
  TSU-51; off before), `live.preset`, `live.policy` (a policy in full, used
  instead of the preset while it is set), `live.enter` and `live.unsure`
  ([the marks](#unsure-phrases), on by default). `tsubame live off`, `tsubame
  live preset calm`, `tsubame live enter twice` and `tsubame live policy
  calm,pause=500` change them ([user-data.md](user-data.md#live-conversion)),
  as `tsubame settings set` does. The host reads them when a composition
  starts; a host without user data has live conversion off (it cannot
  read what the user chose, and an off must not be overridden) and the
  others at their defaults. A
  sandboxed application has no live conversion whatever they say: the
  requests are refused there, because the policy's timer and pushes run on
  one thread shared by every connection and outside a sandboxed
  connection's time budget
  ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).
  Switched off, nothing changes for that user: the frontends keep
  converting on Space with the requests they used before, and the tests of
  that path are unchanged (they run for a user who switched it off).
* **The keystroke path.** The policy runs on the key's own request, before
  the reply: it is what the reply carries. It costs microseconds; `bench
  ipc` times a key with live conversion on and off, and the policy alone
  ([measured below](#with-edits-and-through-the-host)).
* **The Windows frontend** uses all of this when the setting is on: keys as
  `EDIT`, the display as the host says, pushed displays from its timer,
  Space as `CONVERTING` and `PHRASES`, Enter as the setting says
  ([windows-frontend.md](windows-frontend.md#live-conversion)). A
  candidate the user chose after Space is committed when they type on, so
  nothing the host does afterwards can replace it; `DECIDE` is not used
  there yet.

## Reproducing

```sh
# Without a model: every preset, dictionary lane only.
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 60

# With the model (build with --features neural, see docs/development.md):
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 60 \
    --neural --no-timings --score-cache answers.tsv \
    --policy steady --policy steady,hold=2 --pace 120,bursty --model-speed 1,4,10,none

# Before and after this work's changes, with an editing typist:
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 60 \
    --neural --no-timings --policy steady,adapt=off,burst=off --policy steady \
    --typist exact,editing --pace 120,bursty --model-speed 1,4

# The same through a real host, in real time (needs tsubame-host and tsubame-infer):
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json \
    --through-host --live --paced-items 6

# Every display of one sentence, to read rather than count:
target/release/tsubame bench typing --data data/ajimee/evaluation_items.json --items 5 \
    --neural --no-timings --policy steady --policy eager --trace 0
```

`--score-cache` keeps the model's answers between runs: a second policy asks
mostly the same questions, so only the first run is slow. `--oracle` replaces
the model with a stand-in that knows the references, for trying a policy
where no model is installed.

The tables above are printed by the "Live conversion study" workflow
(`.github/workflows/live-study.yml`), which runs when the policy, the
verifier or the simulation changes; they are from its run of 2026-12-10 (the
runner reported an AMD EPYC 9V74, four logical cores). Two runs do not agree
to the last digit: where the model is nearly undecided its answer can fall
either way, and the typing benchmark of the same day's CI run counted 49 of
the 60 AJIMEE sentences right with `steady` where the study counted 50.