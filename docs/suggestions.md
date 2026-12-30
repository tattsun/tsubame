# Suggestions while typing

While the user types, a list under the composition offers what they may be
about to type: phrases they committed before, their own dictionary words,
and words of the system dictionary that begin with what is typed. Tab
enters the list and Enter takes the selected entry, so a phrase typed every
day takes three or four keys instead of twenty. The settings call this
サジェスト.

## What tsubame does

**When the list appears.** From the first kana by default, and only

* while typing hiragana (another input mode hides it);
* with the cursor at the end of the composition;
* outside a Latin run;
* in an ordinary field ([below](#where-nothing-is-suggested)).

The input history and the user dictionary suggest from the first kana. The
system dictionary waits for the second, because from one kana it can only
guess wildly. While a romaji key is pending, a suggestion must go on with a
kana that key can still become: after `きょうt` only words that continue
with た, ち, つ, て, と or っ are shown.

In [live conversion](live-conversion.md) the list comes and goes by the
same rules and has the same keys.

**Where the entries come from**, in this order:

1. The [input history](#the-input-history), heaviest first.
2. The user dictionary, in the order of the readings. This includes the
   entries marked `サジェストのみ`, which are offered only here and never as
   a conversion; they are also offered when their reading is typed in full.
3. The system dictionary: its best words whose reading begins with what was
   typed and is longer than it. Words that never start a phrase (particles,
   auxiliaries, suffixes) are left out, and so are the reading and spelling
   of an entry marked `抑制単語` in the user dictionary.

What the user [took off the list](#taking-a-suggestion-off-the-list) is left
out of both dictionaries, and the next best words take their places.

The history comes first because a phrase this user types every day belongs
before a word the dictionary thinks likely. Each text is offered once.
Nothing comes from a network: the engine has no network code.

**How many.** Five by default, settable from 1 to 9.

**Space is not affected.** Space converts what was typed, and its list of
candidates holds conversions of that reading only. The two lists share a
window but are never shown at the same time.

### Keys

The keys come from the key table, as every other key does
([windows-frontend.md](windows-frontend.md#key-tables)), in two stages of
their own:

* `Suggestion`: the list is shown and nothing in it is selected. A key
  without a line there does what it does at `Composition`.
* `Prediction`: an entry is selected, and the composition shows it. A key
  without a line there does what it does at `Conversion`: the keys that walk
  the candidates walk the list, Enter commits the entry, and the keys that
  end a conversion (`Cancel`, `StepBack`) go back to what was typed. Any
  other key leaves the list and then does what it does with the list shown.

Characters are not in the table. Once an entry is selected the entries are
numbered: a digit commits that entry, and any other character commits the
selected one and starts the next composition with it. A click on an entry
commits it.

The commands:

| Command | What it does |
|---|---|
| `PredictAndConvert` | Selects the first entry; in the list (and while converting) the next |
| `PredictAndConvertPrev` | Selects the last entry; in the list the previous |
| `CommitFirstSuggestion` | Commits the first entry without selecting it |
| `DeleteSelectedCandidate` | [Takes the selected entry off](#taking-a-suggestion-off-the-list), wherever it came from, and selects the next |

`PredictAndConvertPrev` is tsubame's own; the other names, and the stages',
are those of Google Japanese Input's keymap format, whose files can be
imported.

What the presets bind (`crates/tsubame-frontend/src/keymap/`):

| Key | `ms-ime` (the default on Windows) | `atok` | `kotoeri` (the default on macOS) |
|---|---|---|---|
| Tab | enter at the first entry; next | the same | the same |
| Shift+Tab | enter at the last entry; previous | in the list: previous | in the list: previous |
| ↓ | enter at the first entry; next | the same; with Ctrl too | the same |
| ↑ | enter at the last entry; previous | in the list: previous; with Ctrl too | in the list: previous |
| Ctrl+N | — | — | enter at the first entry; next |
| Space | converts; in the list: next | the same | the same |
| Enter | commits what was typed; in the list: the entry | the same | the same |
| Shift+Enter | commits what was typed; in the list: the entry | commits the first entry | commits the first entry |
| Ctrl+Enter | commits what was typed; in the list: the entry | commits the first entry | — |
| Shift+Delete, Ctrl+Delete | in the list: takes the entry off | the same | the same |
| Shift+Backspace | in the list: back to what was typed. **On the Mac**, where this is ⇧delete: takes the entry off | the same | the same |
| Esc, Backspace | as without suggestions; in the list: back to what was typed | the same | the same |

The lines of `atok` and `kotoeri` are Mozc's keymaps of the same name
(`src/data/keymap/atok.tsv` and `kotoeri.tsv`; licence in
[`THIRD_PARTY_NOTICES`](../THIRD_PARTY_NOTICES)). A user who wants
Shift+Enter to take the first entry with `ms-ime` too adds the line
`Suggestion	Shift Enter	CommitFirstSuggestion` to their key table.

**Shift+Backspace on the Mac** is one line that `Preset::keymap_on`
(`keymap/mod.rs`) lays over every preset there, so that the presets stay the
same files on both systems. A Mac's delete key is Backspace, and a laptop has
Delete only as fn+delete. With no entry selected all of these keys do what
they do without a list, so nobody loses a suggestion while deleting what they
typed.

**The user's own key table comes first.** A line of theirs for one of these
keys at `Prediction` replaces the preset's. A line at `Conversion` for a key
with Shift does too: whoever gave Shift+Delete another job while converting
finds that job in the list as well. A complete table, used over no preset
(`keys.preset` is `none`), has only its own lines: an export of Google
Japanese Input binds Ctrl+Delete and not Shift+Delete, and stays that way
until the user adds the line `Prediction	Shift Delete	DeleteSelectedCandidate`
(on the Mac `Prediction	Shift Backspace	DeleteSelectedCandidate`).

**The line under the list** says, in small faint letters, the one key that
matters now: before anything is selected the key that selects (`Tab 選択`,
`tab 選択` on the Mac), and with an entry selected the key that takes it off
(`Shift+Delete 削除`, `⇧delete 削除`). It comes from the key table in use
(`hints.rs`): with other keys bound it names those, and with none it is left
out. The window has room for both texts from the start, so neither its size
nor the entries move when one takes the other's place. A conversion's list
has no such line.

**Committing a suggestion.** The host takes the text for the suggestion's
whole reading, not for the part that was typed. The converter learns from it
as from a conversion, and the history records it again.

### Where nothing is suggested

* **Secure input and private fields.** Nothing at all, not even from the
  system dictionary, when the frontend has switched *secure input* on for the
  field ([user-data.md](user-data.md#secure-input)): a password field or, on
  Windows, a field that declares itself private, such as those of a private
  browser window. Nothing typed there is recorded. On macOS such a window is
  not recognised: private mode is for that.
* **Private mode** (the setting `private`,
  [user-data.md](user-data.md#private-mode)) makes the same promise for every
  application, so it has the same rule. The history kept before stays, and is
  offered again once private mode is off.
* **With learning off** the system dictionary still suggests. The history
  and the user dictionary do not, and nothing is recorded.
* **While the host restarts or loads.** The first key typed after the host
  went away hides the list, and the next list is the new host's answer. An
  Enter pressed while waiting commits what was typed, never a suggestion. A
  key of the list pressed before any other key still works on the list shown:
  it was given for exactly that text, and committing an entry needs no host.
* **Sandboxed applications on Windows**, as follows.

### Sandboxed applications

On Windows, Store applications, the Start menu's search box, Settings and
low-integrity processes reach the host through an endpoint of their own,
under stricter rules ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).
There, tsubame shows no suggestions, and nothing committed there is recorded
in the history.

The reason is that the list is the history. A process in a sandbox may be
hostile, and a process that gets suggestions can read what the user wrote in
other applications. A list of the system dictionary's words alone would
reveal nothing, but it would not be the list the user knows, so it is left
out too. The text service does not ask for suggestions in a sandbox, and on a
sandboxed connection the host refuses the request for them, every request
that counts, lists or changes the history, and reading the `suggest.*`
settings (`suggest.hidden`, the list of what was taken off, among them).

On macOS, applications in App Sandbox get suggestions, and what is committed
there is recorded, as in any other application. The input method is a process
of its own there, not a part of the application, and Safari, Mail, Notes and
everything from the App Store run in App Sandbox: the Windows rule would take
suggestions away from most typing on a Mac. tsubame relies on macOS here and
has no guard of its own
([macos-frontend.md](macos-frontend.md#applications-in-app-sandbox)).

## Settings

The engine host keeps them with the user's other settings
([user-data.md](user-data.md#settings)), and a change applies in every
application from the next keystroke. They are on the settings window's
サジェスト page, and on the command line
(`tsubame settings set <NAME> <VALUE>`):

| Name | Values | Default | What it does |
|---|---|---|---|
| `suggest.show` | `on`, `off` | `on` | Whether the list is shown at all. Also `tsubame suggest on`, `tsubame suggest off` |
| `suggest.count` | `1` to `9` | `5` | How many entries at most |
| `suggest.min-chars` | `1` to `9` | `1` | Kana typed before anything is suggested (the system dictionary never before the second) |
| `suggest.history` | `on`, `off` | `on` | Suggest from the input history and the user dictionary. Off, the history is still kept. 「発表中は履歴を出さない」 switches it off until it is chosen again: on Windows in the menu of the taskbar's あ / A ([windows-frontend.md](windows-frontend.md#from-the-text-service)), on macOS in the input menu ([macos-frontend.md](macos-frontend.md#the-input-menu)) |
| `suggest.dictionary` | `on`, `off` | `on` | Suggest from the system dictionary |

`tsubame suggest status` shows the settings, how many entries the history
holds and how many words are taken off. A host without user data (the one that serves elevated programs on
Windows) has the defaults, suggests from the system dictionary only, and
changes none.

A frontend asks the host for suggestions once per connection. They then come
in the reply to each key, so that a key press stays one round trip
([ipc-protocol.md](ipc-protocol.md)).

## The input history

The history ([`user/history.rs`](../crates/tsubame-core/src/user/history.rs))
keeps (reading, text) pairs. **It is what the user wrote**: a commit of
`お世話になっております` is kept as that text. With each pair it keeps a
weight and the commit at which the pair was last used, and nothing else: no
time of day, no application, no neighbouring text.

**What is recorded.** Each commit that is a conversion of its reading adds

* the whole commit;
* each of its phrases (文節), if it has more than one, except phrases made
  only of particles or auxiliaries (`は`, `ですね`).

**What never is**, neither as a whole commit nor as a phrase:

* a date or a time, the answer to a calculation, or an address from a postal
  code ([special-conversions.md](special-conversions.md)). A date would be
  wrong the next day, an answer is worked out again whenever it is asked for,
  and an address would be put on disk;
* a number of more than eight digits, typed or converted, in one run or in
  groups ([below](#long-numbers)), and no group of it either;
* a single kana;
* a reading or a text of more than 192 bytes (64 kana). The phrases of a
  longer commit are still recorded;
* anything committed under secure input, in private mode, with learning off,
  or in a sandboxed application on Windows;
* a live conversion committed as shown while part of it is still held back
  in kana: the user did not choose that spelling. A word ended with a single
  `n` and converted ([live-conversion.md](live-conversion.md#an-n-at-the-end))
  is recorded, as with `nn`.

**Text that was not typed.** A [reconversion](reconversion.md) takes text back
from the document, which may not be the user's own writing. Committed
unchanged or cancelled, it records nothing; changed, only the phrases the
user changed. Once the user types into it, it is recorded like any other
composition.

Taking a commit back takes back what it recorded.

**Ranking and size.** A use adds one to a pair's weight, and the weight
halves for every 1,000 commits after the pair was last used. A phrase typed
every day stays on top, while one typed often a year ago falls behind one
typed twice this morning. The store keeps 10,000 pairs: once it is a few
hundred over, it drops the lightest. Nothing is dropped for its age alone.

**Seeing and deleting it.**

* Shift+Delete on an entry of the list (⇧delete on the Mac), or
  `tsubame suggest forget <READING> <TEXT>`, removes it.
* The settings program's 覚えたこと page shows the whole history in a window
  of its own when the user asks, the last used first, and deletes the entries
  they select ([user-data.md](user-data.md#seeing-what-was-learned)).
* `tsubame suggest clear`, or 入力履歴を消去 in the settings window (and in the
  input menu on macOS), forgets all of it.
* `tsubame learning clear` clears the history together with what was learned.

What is deleted is deleted on disk too. If a dictionary has the entry as
well, [the next section](#taking-a-suggestion-off-the-list) applies: the word
is remembered as one not to suggest. On a Mac with a released tsubame the
command-line tool does not reach the host ([user-data.md](user-data.md)); the
settings app and the input menu do the same.

**Why a store of its own.** The learning data ([learning.md](learning.md))
keeps weights for single words, looked up by their exact reading.
Suggestions need whole phrases, a lookup by the beginning of the reading, and
a ranking of their own. The two also differ in what they reveal: the learning
data shows which words were corrected, the history shows sentences. So the
history has its own file (`input-history.tsv`) and its own ways to delete,
and otherwise follows the rules of the learning data: the same directory and
permissions, a checksum, an atomic replacement when it is written, a damaged
file set aside ([user-data.md](user-data.md)). On Windows it is also encrypted
([user-data.md](user-data.md#encryption)).

### Taking a suggestion off the list

Shift+Delete on an entry says: do not offer me this. Where the entry came from
does not matter to the user, so it does not matter to the key:

* **From the input history** it is deleted, in memory and on disk.
* **If a dictionary would offer it** (the system's or the user's), it goes on
  a list of its own
  ([`user/hidden.rs`](../crates/tsubame-core/src/user/hidden.rs)) and is no
  longer suggested on the way to that reading. Otherwise a word deleted from
  the history would be back at the next key, from the dictionary. The list
  shows texts, not readings, so another reading of the same text does not
  bring it back either while the two begin alike: `日本`, taken off for
  `にほん`, is not offered after `に` for `にっぽん`.
* **Nothing else is remembered.** A sentence that only the history had is
  gone, and is not kept as "deleted" either.

Only suggestions change. Space converts to the word as before, which is the
difference from `抑制単語`, and an entry of the user dictionary stays
registered.

**It comes back**

* when the user commits the word themselves, converted from its reading: they
  have a use for it after all;
* from the settings program's 覚えたこと page: 「サジェストから消した候補」
  lists what was taken off, and 「戻す」 puts the selected rows back. Nothing
  is asked first, since nothing is lost;
* with `tsubame suggest restore <READING> <TEXT>`; `tsubame suggest hidden`
  prints the list;
* all of it, when the input history or everything learned is cleared.

The list holds the last 1,000 (reading, text) pairs, 48 KB at most, in
`hidden-suggestions.tsv`, under the history's rules
([user-data.md](user-data.md)). In private mode and in secure input, where
nothing is suggested, nothing is put on it, and a commit there takes nothing
off.

**A key hardly notices it.** While the list is empty nothing is looked up, and
otherwise one hash for each word about to be offered, however long the list
is. With 1,000 words on it, all of them words that would have been offered to
these very keys, the search took 7.5 µs instead of 5.1 µs at p95, because it
has to look further for the next best.

### Long numbers

A number of more than eight digits is more likely a telephone, card or
account number than something to suggest again. Eight, because a date
(`20261225`), a postal code and most amounts have no more.

**What counts as one number**
([`user/long_number.rs`](../crates/tsubame-core/src/user/long_number.rs)):
digits of either width with nothing between them but hyphens and dashes of
either width, the long vowel mark (the hyphen key types `ー`), spaces and
parentheses. `090-0000-0000`, `０９０ー００００ー００００`, `0000 0000 0000 0000`
and `03(0000)0000` are one number each. The whole commit is looked at: the
converter makes a phrase of each group, and none of them is recorded. The
phrases around the number are.

**What does not:**

* Digits with a comma, a full stop, a slash or a colon between them. Those
  write amounts, decimals, versions, dates and times: `1,234,567,890`,
  `2026/12/25 10:30`.
* A date with hyphens, `2026-12-25`: a year from 1900 to 2099, a month and a
  day. It has only eight digits, but a time or another date may follow it.
  The number before it ends there, and another may begin after it.
* The numbers of an address with hyphens, `1-23-45-1203`: at most four
  groups, none but the last of more than two digits, and that one of four at
  most. A telephone number has a longer group before its last.

In doubt it counts: `10000-20000` is one number of ten digits. Losing a
suggestion costs a few keys, and a card number kept on disk may cost more.

**Numbers kept before this rule.** Up to version 0.5.2 only unbroken runs
counted, so numbers in groups are in the histories of those versions. The
host drops them when it loads the history, along with the groups that were
recorded in the same commit and not used since, and writes the file again at
once. Kept, they would still be suggested, and stay on disk until the store
is full. What cannot be told apart stays: a group that was used again on its
own.

## Speed: does it slow a key press?

`tsubame bench latency` types 200 sentences key by key, 48,985 keystrokes,
with and without five suggestions. Through the engine host, two connections
are timed in the same rounds, after every reading was committed once so that
the history has something to offer. Version 0.5.2, in CI on GitHub's Linux
runners ([benchmarks.md](benchmarks.md)):

| One keystroke, p50 / p95 | without suggestions | with 5 |
|---|---|---|
| In process, no user data | 2.6 / 6.1 µs | 3.2 / 7.8 µs |
| In process, with a user dictionary, lessons and a history | 3.0 / 6.8 µs | 3.9 / 8.4 µs |
| Through the engine host | 38.8 / 48.8 µs | 39.4 / 49.9 µs |

Through the host, suggestions came with 74% of the keystrokes and cost 0.6 µs
at the median and 1.1 µs at p95. The goal is a p95 under 2 ms for readings of
up to 30 kana.

The search of the system dictionary by the beginning of a reading needs an
index, which the host builds while it starts, in about 21 ms, beside the
checks of the dictionary ([benchmarks.md](benchmarks.md#host-start-up)). So no
keystroke waits for it.

### Drawn after the key

On Windows the list's window costs far more than the search. Finding out
where the text is, measuring the entries, and moving and painting a window
inside the key's handling would slow every key that shows a list. So the text
service draws the list after the key, without a thread of its own
([windows-frontend.md](windows-frontend.md#candidate-window)):

* **The key** updates the composition and starts a timer on the text
  service's hidden window. Windows delivers a timer message only once the
  application's thread has no key, no posted message and nothing to paint
  left, so the composition is on screen first, and a burst of keys is usually
  drawn once, when it is over.
* **The timer** asks the application for a read-only edit session, reads
  where the composition is, and measures, places and shows the list. A layout
  change while the list is shown starts the same timer again rather than a
  session of its own. The window is moved only when its place or size
  changes, and keeps its width while the composition grows from the same
  place.
* **Hiding is not delayed.** A key that leaves nothing to list hides the
  window at once, and so does one that starts another composition or ends a
  conversion.
* **Keys do not wait for the drawing.** Tab, ↓, Enter and the digits work on
  the list whether or not it has been drawn yet.
* **An application that never delivers the timer** (its message loop fetches
  only its own window's messages): the first key after the list has waited
  100 ms draws it itself.

The price is that the list appears a moment after the text: one tick of
Windows' timer, at least 10 ms and about 16 ms at the default resolution.

The candidate window of a conversion is drawn inside the key. The macOS
input method asks the application where the text is only once the keys have
paused ([macos-frontend.md](macos-frontend.md#the-candidate-window)).

## Quality: is what the user wants in the list?

`tsubame bench suggest` uses the dev half of the KNB corpus, never the held-out
half ([evaluation.md](evaluation.md)). It plays each of the 39 authors as a
user, going through their sentences in the order they were written:

1. Before a sentence is committed, each of its phrases is typed on its own,
   kana by kana.
2. After every kana but the last, the bench checks whether the list holds the
   whole phrase, or a beginning of it that is longer than what was typed.
3. The author's text is committed, which adds it to the history.

So no phrase is looked for in a history that holds its own sentence. The
result is the same on every machine. CI fails if fewer than 22% of the phrases
are offered whole before their last kana.

With five suggestions, 14,399 phrases of 2,167 sentences (11 are skipped
because the dictionaries cannot spell them), in 0.5.2:

| Kana typed | Phrases longer than that | System dictionary alone: the whole phrase / that or a beginning of it | Every source: the same |
|---|---|---|---|
| 1 | 14,399 | 0.0% / 0.0% | 9.3% / 15.0% |
| 2 | 13,382 | 11.2% / 43.4% | 18.5% / 48.2% |
| 3 | 10,920 | 12.8% / 44.3% | 18.9% / 49.1% |
| 4 | 7,456 | 6.1% / 28.4% | 11.4% / 32.2% |
| 5 | 4,831 | 4.3% / 23.6% | 8.4% / 27.0% |

* **Offered whole before the last kana:** 15.9% of the phrases with the system
  dictionary alone, 24.2% with every source.
* **Kana left untyped**, by taking the whole phrase the first time it was
  offered: 5.1% of all phrase kana, and 10.2% with every source.
* **Where the phrase first came from**, with every source: the history in
  47.3% of cases, the system dictionary in 52.7% (the simulated users have no
  user dictionary).
* **The history helps more as it grows:** 21.4% of the phrases offered with 0
  to 9 earlier sentences, 30.7% with 200 or more. The system dictionary alone
  stays between 14.7% and 17.0%.

It cannot tell whether a person would look at the list and take what is there,
which costs a glance and two keys; what happens with several phrases in one
composition, where the history suggests only at the start; anything beyond
blog posts by university students; or what a history of months looks like,
since the longest simulated user wrote a few hundred sentences.

## Limits

* The list only completes what is being typed. Nothing is suggested before
  the first key, after a commit, or for the next words of a sentence: the
  language model only judges conversions, and writing a continuation would
  have to fit the time of a key press.
* Dates, times and conversions (`きょう` to today's date) are not in this
  list. Space offers them ([special-conversions.md](special-conversions.md)).
* `抑制単語` takes a word from the system dictionary, not from what the user
  wrote: a phrase in their history with that reading and spelling is still
  suggested, until they delete it from the list.
* A word [taken off the list](#taking-a-suggestion-off-the-list) is off as it
  is spelled. The longer words that contain it are other words.
* The history is encrypted on Windows, and a text file on macOS and Linux.
  What it is protected from, and what not:
  [user-data.md](user-data.md#encryption).
* A [long number](#long-numbers) is not recognised if something else is
  between its groups (`090.0000.0000`, `090の0000の0000`), if it is written in
  kanji numerals and was not typed in digits, or if it was committed piece by
  piece.
