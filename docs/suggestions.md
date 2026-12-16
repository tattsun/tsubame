# Suggestions while typing

While the user types, a list under the composition offers what they may be
about to type: phrases they committed before, their own dictionary words,
and words of the system dictionary that begin with what is typed. Tab
enters the list and Enter takes the selected entry, so a phrase typed every
day takes three or four keys instead of twenty. Microsoft IME calls this
予測入力 and Google Japanese Input calls it サジェスト.

> **How this was made.** An AI model did all of the following. Nobody else
> has checked it.
>
> * It researched what the other input methods do, by reading Microsoft's
>   and Google's help pages, press articles and the Mozc source code.
> * It wrote the code and the tests.
> * It ran the measurements below.
>
> **No person has typed with this list.** On Windows, the only evidence is
> a probe on a CI runner: it typed into two test windows and checked that
> the list appears and that a suggestion can be committed
> ([below](#what-is-verified-and-what-is-not)).

## What the others do

The research was done on 2026-12-10. Mozc facts come from the source at
commit [`2b9916d`](https://github.com/google/mozc/tree/2b9916deb8204f121a91e6ddad7bf88f0567d706).
Sources:

* **M-ime-support**: Microsoft's support page
  [Microsoft Japanese IME](https://support.microsoft.com/ja-jp/windows/microsoft-japanese-ime-da40471d-6b91-4042-ae8b-713a96476916).
* **m-mynavi-series, m-hp-faq, m-fujitsu-faq**: press articles and PC
  makers' FAQs (Mynavi, HP, Fujitsu), listed in
  [parity.md](parity.md#sources). *sec.* marks a fact that only
  such a secondary source gives.
* **Z**: files in the Mozc source.
* **G**: Google Japanese Input help pages:
  [サジェスト](https://support.google.com/ime/japanese/answer/166768) and
  the [FAQ](https://support.google.com/ime/japanese/answer/166771).

| | Microsoft IME | Google Japanese Input / Mozc |
|---|---|---|
| On by default, and from when | On. Sec.: from the first character. The choices are オフ, 1文字, 2文字 and 3文字 (m-mynavi-series, m-fujitsu-faq) | On (`use_history_suggest`, `use_dictionary_suggest`, Z `protocol/config.proto`). The history suggests from the first character; dictionary words need three characters before Tab (`min_key_len`, Z `prediction/dictionary_decoder.cc`) |
| Sources | Switches for the input history, the system dictionary and an online service that is off by default and sends what is typed to Microsoft (M-ime-support) | The input history and the system dictionary; the history comes first and the dictionary only fills what is left (Z `prediction/predictor.cc`). Nothing is sent anywhere (G FAQ) |
| How many | Sec.: 5 at first, up to 9 after ↓ or Tab (m-mynavi-series). Not confirmed by Microsoft, nor whether the number can be changed | 3 by default, 1–9 (`suggestions_size`, Z `config.proto`, `predictor.cc`) |
| Entering the list | Tab, Shift+Tab, ↓, ↑ (M-ime-support) | Tab or ↓ (Z `data/keymap/ms-ime.tsv`, the default keymap on Windows) |
| In the list | Tab and ↓ move down; Shift+Tab and ↑ move up; a digit picks; Enter commits the selected entry (M-ime-support) | The same keymap. Typing on commits the selected entry (G) |
| Enter before entering the list | ❓ | Commits what was typed, not a suggestion (`Composition Enter Commit`); Shift+Enter commits the first suggestion |
| Esc | ❓ | Throws the composition away (`EditCancel`) |
| Forgetting one entry | Ctrl+Delete or an × button. Some entries, such as dates, cannot be removed (M-ime-support) | Ctrl+Delete, in the list opened with Tab only, and only on history entries (Z `converter/converter.cc`) |
| Space | Converts. The conversion list holds candidates for exactly what was typed, without predictions (M-ime-support) | Converts. The conversion list adds history entries for exactly the same reading only |
| Password fields | ❓ Microsoft's rule for all text services: "All passwords fields should have text services disabled" | Nothing is suggested. On Windows the password scope switches to direct input (Z `engine/engine_converter.cc`, `win32/tip/tip_input_mode_manager.cc`) |
| Private mode | Ctrl+Shift+F10. Nothing typed in it is kept. Whether older history is still shown is ❓: two secondary sources contradict each other (m-hp-faq and a 2016 press article) | Secret mode: no history suggestions and nothing learned. Dictionary suggestions continue |
| History size, ranking | ❓ | 10,000 entries (Z `prediction/user_history_storage.cc`), ranked by last use, with shorter entries and bigrams boosted |
| Clearing | 入力履歴の消去. Sec.: it clears the predictions too (m-mynavi-series) | One button that clears both the learning and the history |
| Suggestions with nothing typed | ❓ | Android only (`zero_query_suggestion`) |

Not confirmed for Microsoft IME:

* how many entries are shown, and whether that can be set;
* what Enter, Esc and Shift+Enter do before the list is entered;
* whether Ctrl+Delete works on dictionary entries;
* the ranking, the size of the history, and where it is kept;
* what the private mode shows.

## What tsubame does

Where the two differ, tsubame follows Microsoft IME, because that is what
a Windows user knows. Where Microsoft's behaviour is not confirmed,
tsubame picks something and says so below.

**When the list appears.** From the first kana by default, as Microsoft
IME does. The list appears only in these conditions:

* while typing;
* with the cursor at the end of the composition;
* not inside a Latin run;
* in an ordinary field.

Only the input history and the user dictionary suggest from the first
kana. The system dictionary waits for the second kana, because with one
kana it guesses wildly. Microsoft IME's behaviour here is not confirmed;
Mozc waits for the third. While a romaji key is pending, the suggestions
must continue with a kana that key can still become. For example, after
`きょうt` only words that go on with た, ち, つ, て, と or っ are shown.

**Where they come from, in order:**

1. The input history ([below](#the-input-history)), heaviest first.
2. The user dictionary. This includes entries marked `サジェストのみ`,
   which are offered only here and never as a conversion.
3. The system dictionary: its best words whose reading begins with what
   was typed and is longer than it.

Mozc uses the same order. Each text is offered once. Nothing comes from a
network: the engine has no network code, so there is no online source.

**How many.** Five by default, settable from 1 to 9.

*Difference:* Microsoft IME reportedly shows up to nine once the list is
entered (sec.). tsubame keeps showing the same five.

**Keys.** They come from the key table, as every other key does
([windows-frontend.md](windows-frontend.md#key-tables)), in the stages
Google Japanese Input has for the list:

* `Suggestion`: the list is shown and nothing in it is selected. A key
  without a line there does what it does at `Composition`.
* `Prediction`: an entry is selected. A key without a line there does
  what it does at `Conversion`: the keys that walk the candidates walk the
  list, Enter commits the entry, the keys that end a conversion
  (`Cancel`, `StepBack`) go back to what was typed. Any other key leaves
  the list and then does what it does with the list shown.

Characters are not in the table: a digit commits that entry, and any
other character commits the selected entry and starts the next
composition with it. The commands:

* `PredictAndConvert`: select the first entry; in the list (and while
  converting) the next. Google Japanese Input's.
* `PredictAndConvertPrev`: select the last entry; in the list the
  previous. tsubame's, for Microsoft IME's Shift+Tab and ↑.
* `CommitFirstSuggestion`: commit the first entry without selecting it.
  Google Japanese Input's.
* `DeleteSelectedCandidate`: remove the selected entry from the input
  history, if it came from there; dictionary words cannot be removed.
  Google Japanese Input's.

What the presets bind (`crates/tsubame-frontend/src/keymap/`):

| Key | Microsoft IME (the default; on macOS, Kotoeri) | ATOK | Kotoeri |
|---|---|---|---|
| Tab | enter at the first entry; next | the same | the same |
| Shift+Tab | enter at the last entry; previous | in the list: previous | in the list: previous |
| ↓ | enter at the first entry; next | the same; with Ctrl too | the same |
| ↑ | enter at the last entry; previous | in the list: previous; with Ctrl too | in the list: previous |
| Ctrl+N | — | — | enter at the first entry; next |
| Space | converts; in the list: next | the same | the same |
| Enter | commits what was typed; in the list: the entry | the same | the same |
| Shift+Enter | commits what was typed; in the list: the entry | commits the first entry | commits the first entry |
| Ctrl+Enter | commits what was typed | commits the first entry | — |
| Ctrl+Delete | in the list: removes the entry | the same | the same |
| Esc, Backspace | as without suggestions; in the list: back to what was typed | the same | the same |

The lines of ATOK and Kotoeri are Google Japanese Input's keymaps of the
same name, as they are (Mozc's `src/data/keymap/atok.tsv` and
`kotoeri.tsv`). The Microsoft IME preset follows Microsoft's page for
Tab, Shift+Tab, ↓, ↑ and Ctrl+Delete (M-ime-support). Microsoft's page does not say
what the other keys do, so they are tsubame's choices:

* Enter and Shift+Enter before the list is entered commit what was typed,
  as without suggestions. Google Japanese Input's Microsoft IME keymap
  has Shift+Enter commit the first entry instead; a line of the user's
  (`Suggestion	Shift Enter	CommitFirstSuggestion`) does that.
* Space moves within the list.
* Esc leaves the list but keeps the composition.

The list is shown only in hiragana mode; another input mode hides it.

When the list is entered, the composition shows the selected entry.

**Relation to the Space list.** None. Space converts what was typed, and
its candidate list holds conversions of that reading only, as in
Microsoft IME. The two lists share a window, but never at the same time.

**Committing a suggestion.** The host is told the suggestion's whole
reading before the commit. The converter learns from it as from a
conversion, and the history records it again.

**Secure input and private fields.** Nothing is suggested at all, not
even from the system dictionary. This applies when the frontend has
switched *secure input* on for the field
([user-data.md](user-data.md#secure-input)): a password field, or a field
that declares itself private, such as a private browser window. Nothing
typed there is recorded. This is stricter than Mozc, which keeps offering
dictionary words in secret mode. The list is a window drawn over the
field, and a password field should show nothing. Microsoft IME's
behaviour here is not confirmed.

**Private mode.** The user can switch on private mode for the whole host:
the setting `private`, in the settings window or with `tsubame settings
set private on` ([user-data.md](user-data.md#private-mode)). It makes the
same promise as secure input, so it gets the same rule: no list in any
application, not even the system dictionary's, and nothing committed
while it is on is recorded in the history. The history kept before stays,
and is offered again once private mode is off. Microsoft IME's private
mode keeps nothing typed in it. Whether it still shows older history is
not confirmed, as the table above says. Mozc's secret mode keeps showing
dictionary words.

**With learning off.** The system dictionary still suggests. The history
and the user dictionary do not, and nothing is recorded.

**While the host restarts or loads.** Keys typed then stay in the
composition as letters until a host answers
([windows-frontend.md](windows-frontend.md)). There is no list meanwhile:
the first key typed after the host went away hides the one shown, and
none comes back however often the timer asks a host that is still
loading. The first list after that is the new host's answer for what is
typed by then. An Enter pressed while waiting commits what was typed,
never a suggestion. A list key pressed before any other key, when the
host has just gone away, still works on the list that is shown: it was
given for exactly that text, and committing an entry needs no host.

### Sandboxed applications

On Windows, Store applications, the Start menu's search box, Settings and
low-integrity processes reach the host through an endpoint of their own,
under stricter rules ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).
There, tsubame shows no suggestions at all, and nothing committed there is
recorded in the history.

The reason is that the list is the history. A process in a sandbox may be
hostile. If it could ask for suggestions, it could type prefixes and read
back what the user wrote in every other application. A list of the
system dictionary's words alone would reveal nothing. It was left out
anyway, because it would be a different list from the one the user knows,
with nothing they typed in it. The host refuses these requests to a
sandboxed connection:

* the request for suggestions (`CONFIGURE` setting 8);
* `SUGGESTION_STATUS`, `FORGET_SUGGESTION` and `CLEAR_HISTORY`;
* reading the `suggest.*` settings.

The text service inside a sandbox does not ask. Whether Microsoft IME and
Google Japanese Input show suggestions in Store applications was not
checked.

On macOS, applications in App Sandbox get suggestions, and what is
committed there is recorded in the history, as in any other application.
The input method is a process of its own there and the only one that
reaches the host. Keys an application makes itself do not reach it (CI
checks this), and the other known ways to make keys need a permission
that already reads every key the user types. Why, and what is left
open: [macos-frontend.md](macos-frontend.md#applications-in-app-sandbox).

## Settings

The settings belong to the user, not to a program. They are settings of
the user's like the key table, kept by the engine host in `settings.tsv`
in the user-data directory ([user-data.md](user-data.md#settings)), and
apply to every connection from its next keystroke. They are changed in the
settings window's サジェスト page, or from the command line
(`tsubame settings set <NAME> <VALUE>`):

| Name | Values | Default | What it does |
|---|---|---|---|
| `suggest.show` | `on`, `off` | `on` | Whether the list is shown at all. Also `tsubame suggest on`, `tsubame suggest off` |
| `suggest.count` | `1` to `9` | `5` | How many entries at most |
| `suggest.min-chars` | `1` to `9` | `1` | Kana typed before anything is suggested |
| `suggest.history` | `on`, `off` | `on` | Suggest from the input history and the user dictionary |
| `suggest.dictionary` | `on`, `off` | `on` | Suggest from the system dictionary |

Other commands:

* `tsubame suggest status` shows the settings and how many entries the
  history holds.
* `tsubame suggest clear` forgets the history, as the settings window's
  入力履歴を消去 does (after asking). The window shows how many entries
  the history has, never what they are.
* `tsubame suggest forget <READING> <TEXT>` removes one entry, as
  Ctrl+Delete does.

Over the protocol ([ipc-protocol.md](ipc-protocol.md)), the settings are
read and changed with `GET_SETTING` and `SET_SETTING`, and the history is
counted and edited with `SUGGESTION_STATUS`, `FORGET_SUGGESTION` and
`CLEAR_HISTORY`. Since version 9 it is also listed, with `LIST_HISTORY`:
the settings program's page 覚えたこと shows it in a window when the user
asks, the last used first, and deletes the entries they select
([user-data.md](user-data.md#seeing-what-was-learned)). A host without
user data (the elevated one on Windows) has the defaults and changes none.

## The input history

`crates/tsubame-core/src/user/history.rs` keeps (reading, text) pairs.
Each commit adds:

* the whole commit;
* each of its phrases (文節), if it has more than one. Phrases of one kana
  and phrases made only of particles or auxiliaries (`は`, `ですね`) are
  left out.

Some text is never recorded, neither as a whole commit nor as a phrase:

* a date or a time, the answer to a calculation, or an address from a
  postal code ([special-conversions.md](special-conversions.md)). The
  first two would be wrong the next day, and the last would put an
  address on disk. Learning skips them for the same reasons;
* a run of more than eight digits, typed or converted. It is more likely
  a telephone or account number than something to suggest again, and
  learning does not keep such numbers either.

A reconversion (再変換, [reconversion.md](reconversion.md)) takes text back
from the document. That text may not be the user's own writing, so it is
recorded only where the user changes it:

* committed unchanged, or cancelled: nothing is recorded;
* changed: only the phrases the user changed, by the rules above, and
  Ctrl+Z after the commit takes them back;
* once the user types into it, it is their composition, and its commit is
  recorded like any other. Learning does the same.

Each pair has a weight. A use adds one to it, and it halves for every
1,000 commits after the pair was last used. A phrase typed every day stays
on top, while one typed often a year ago falls behind one typed twice this
morning. At most 10,000 pairs are kept, as in Mozc. When the store is
full, the lightest pairs are dropped. A lookup costs a logarithmic search
plus a walk over the pairs that match.

**Why a store of its own, and not the learning data.** The learning data
([learning.md](learning.md)) keeps weights for (reading, spelling) pairs of
single words. The converter uses them to prefer one candidate over
another, and looks them up by exact reading. The history needs three
things the learning data cannot give:

* whole phrases and sentences, which are many words;
* a lookup by the beginning of the reading;
* a ranking of its own.

It also differs in what it reveals. The learning data shows which words
were corrected. The history *is* what the user wrote: a commit of
`お世話になっております` is kept as that text.

So it gets its own file (`input-history.tsv`), its own clear command and
a way to delete one entry. It also follows every rule of the learning
data:

* it is in the same directory, with the same permissions;
* it is written in the same way, with a checksum and an atomic
  replacement;
* a damaged file is set aside in the same way;
* it is governed by the same learning switch;
* it records nothing under secure input;
* `tsubame learning clear` clears it too.

## The protocol

Protocol version 6 adds new message types only. Nothing existing was
renumbered or reshaped ([ipc-protocol.md](ipc-protocol.md)). Version 4 is
reconversion ([reconversion.md](reconversion.md)) and version 5 the user's
settings, which were merged first; the suggestion settings are settings of
version 5. The suggestion types are in a block of their own, 0x70 to 0x72
and 0xF0 to 0xF1, away from those that other additions in progress have
taken.

* A connection asks for suggestions with `CONFIGURE` setting 8, giving how
  many it can show.
* After that, a composition that has suggestions comes back as `SUGGESTED`
  (`0xF0`): the same body as `COMPOSITION` with the list after it. A
  composition without suggestions is still `COMPOSITION`, byte for byte
  as before.
* A key press therefore stays one round trip.
* The decoder is strict and bounded: at most 16 entries on the wire, each
  text and reading at most 1,024 bytes. The host sends at most 9. The
  decoder is fuzzed, with new seeds in `fuzz/seeds/`.
* An older host or client never sees the new types. The client does not
  send setting 8 or the new requests on a connection that negotiated
  version 5 or older, and a host refuses them there as unsupported.
* Live conversion (version 7, [live-conversion.md](live-conversion.md))
  sends `DISPLAY` instead of a composition. The same list comes at its
  end, worked out as for `SUGGESTED`, while the caret is at the end of the
  composition; committing a suggestion's text works the same way there.

## Measurements

### Speed: does it slow a key press?

`tsubame bench latency` types the AJIMEE-Bench readings key by key. Each
keystroke runs the composer and an incremental conversion, with and
without a lookup of five suggestions. It does this twice:

* in-process;
* through the engine host, on two connections in the same rounds: one
  that shows suggestions and one that does not.

Before the host is timed, every reading is committed once, so that the
history has something to offer at most keys. The table gives p50 and p95
over all 48,985 keystrokes. Numbers are from GitHub-hosted runners, which
are shared machines, so expect noise.

| Keystroke, p50 / p95 | main | this change, no suggestions | this change, 5 suggestions |
|---|---|---|---|
| Linux, in-process, no user data | 2.9 / 6.9 µs | 2.5 / 6.1 µs | 3.5 / 7.9 µs |
| Linux, in-process, with user data | 3.1 / 7.3 µs | 3.0 / 7.0 µs | 4.3 / 8.8 µs |
| Linux, through the host | 49.0 / 64.5 µs | 37.3 / 47.2 µs | 39.1 / 48.8 µs |
| Windows, through the host (fixture dictionary) | 60.7 / 81.9 µs | 56.0 / 76.1 µs | 63.9 / 83.7 µs |

The runs: main at commit 3c16024 (CI run 48658468260, Linux on an AMD
EPYC 7763, Windows on an AMD family 25 model 1); this change at commit
1eb2378, its merge of that main (CI run 48659558466, Linux on an AMD EPYC
9V74, Windows on an AMD family 25 model 1). **On Linux the "main" column
ran on another processor** and cannot be compared with the other two:
the numbers are lower with this change only because its runner was
faster. On Windows both runs had the same kind of processor. The two
right-hand columns come from the same run, and through the host from two
connections timed in the same rounds.

What suggestions cost per keystroke, from those two columns:

* in-process, 1.0 µs at p50 and 1.8 µs at p95 with no user data, 1.3 and
  1.8 µs with a user dictionary and a history;
* through the host, 1.8 and 1.6 µs on Linux and 7.9 and 7.6 µs on
  Windows. Suggestions came with 74% of the Linux keystrokes and 97% of
  the Windows ones.

The sync lane's goal is a p95 under 2 ms for readings of up to 30 kana
([benchmarks.md](benchmarks.md#latency)): the cost is at most 0.4% of it.

Whether a keystroke *without* suggestions got slower cannot be read from
the Linux runs, which landed on different processors. The Windows runs
had the same kind of processor, and keystrokes without suggestions were
not slower through the host there: 56.0 / 76.1 µs against main's 60.7 /
81.9 µs, a difference within a shared runner's noise. On one machine
outside CI, builds of main and of this change were run alternately:
keystrokes without suggestions took the same time in-process. Through
the host that machine varied by 15% from run to run, which hides any
difference smaller than that. These checks were run by the AI model that
wrote this document.

**Starting the host.** The host builds the index of the search by
beginning of reading while it starts, before it says it is ready, so that
no keystroke waits for it. `tsubame bench latency` prints how long the
index takes on the machine it runs on (in CI, in the run's summary). It
happens once each time the host starts. In CI run 48659558466 it took
16.6 ms on Linux. The host then built it after verifying the dictionary,
so it was ready that much later: on Windows, with the full dictionary (the
probe's runs, 48658468303 for main and 48659558464 for this change), the
host converted its first keys 14 to 22 ms later after its launch than
main's did (204 and 212 ms against 190 ms), and used 3.5 MiB more memory
when ready (71.6 against 68.1 MiB). Since the parts of that verification
run at the same time ([benchmarks.md](benchmarks.md#host-start-up)), the index is built in the
lane that checks the trie it walks, after that check, while the checksum
is still running: the start waits for it only if that lane finishes after
the checksum. The host's log gives both times (`prediction index` and
`checksum`).

**Inside the Windows text service, as first built.** The list is drawn
at most keys, where the text service before suggestions drew a window only
for the candidate list. When the list was added (PR #23) it was drawn
inside the key's own handling; it is now drawn after the key
([below](#drawn-after-the-key)). The rest of this paragraph and the next
are about that first version. The probe measures inside the DLL while it
types. Each run types three times. Two pairs of runs were compared, each
pair on the same kind of runner (AMD family 25 model 1): an earlier one (CI
runs 48628281496 for main and 48632655046 for the suggestions, before the
key tables) and the latest one (48658468303 for main at 3c16024 and
48659558464 for the suggestions at 1eb2378):

| Per consumed key, mean | first | second | third |
|---|---|---|---|
| main, earlier | 1,446 µs | 1,053 µs | 1,297 µs |
| with suggestions, earlier | 1,544 µs | 837 µs | 1,195 µs |
| main, latest | 1,532 µs | 1,009 µs | 1,339 µs |
| with suggestions, latest | 2,012 µs | 1,205 µs | 1,566 µs |

In the earlier pair the difference was within what the three repetitions
vary by. In the latest pair the suggestions were slower in every
repetition, by 0.2 to 0.5 ms per key (15% to 30%). The median key was in the same
bucket of the probe's histogram in both pairs (at most 1.6 ms in the first
two repetitions, at most 3.2 ms in the third), so the difference is in
the slower keys. What the suggestions added per repetition:

* about 270 drawings of the list window (about 300 windows drawn where
  main drew about 30). A drawing whose contents and position have not
  changed is skipped;
* about 160 edit sessions, which place the list under the composition
  (about 760 where main had about 600);
* 20 keys, for the probe's own checks of the list.

An earlier version, which drew the list again at every key, was 0.5 to
0.8 ms slower per key on the same runner. No person has typed with it to
say whether any of this can be felt.

**Where the time went.** The probe's timers split the second repetition
of the latest pair: 582 keys, 273 of them showing the list. Each row is
that repetition's total, the list inside the key minus no list at all:

| Part | Extra per repetition | Per key, on average |
|---|---|---|
| All key handling (`key_down`) | 134 ms | 0.23 ms |
| Moving and showing the list window (`SetWindowPos`), 211 times at 279 µs | 51 ms | 0.09 ms |
| Measuring the entries for the window's size, 211 times at 83 µs | 13 ms | 0.02 ms |
| Edit sessions apart from the window: the composition's rectangle (`GetTextExt`) at every key with the list, and about 160 read-only sessions that place the list again after the application lays the text out | 51 ms | 0.09 ms |
| The state machine | 10 ms | 0.02 ms |

90 of the 301 showings found the list unchanged and skipped. A key that
shows the list pays about 0.4 ms, which is the window and the rectangle;
a key that does not show it pays only the state machine's part. The edit sessions' time is
counted wherever they ran. The rows add up to nearly all of `key_down`'s
difference, so most of them ran inside the key's handling.

#### Drawn after the key

Since TSU-43 the list is drawn after the key, without a thread of the
text service's own
([windows-frontend.md](windows-frontend.md#candidate-window)):

* **The window and its size** (the first two rows above). The key's edit
  session updates the composition and starts a timer on the text service's
  hidden window; it measures nothing and moves nothing. Windows delivers a
  timer message only once the application's thread has no key, no posted
  message and nothing to paint left. So the composition is on screen
  first, and a burst of keys is usually drawn once, when it is over. A
  timer that falls due while keys are still arriving can go off between
  two of them (the probe saw it in the plain edit control on slow
  runners); the list is then drawn once more, between keys, never inside
  one.
* **The rectangle** (the third row). The key's session no longer asks
  where the composition is. The timer asks the application for a read-only
  edit session, reads the rectangle there, and measures, places and shows
  the list. A layout change while the list is shown re-arms the same timer
  rather than asking for a session of its own: one session for however
  many changes come before it goes off.
* **Smaller steps.** The window is only moved when its place or size
  changes; otherwise it is repainted. While the composition grows from the
  same place, the window keeps its width instead of narrowing.
* **What stays as it was.** The candidate window of a conversion is drawn
  inside the key. A key that leaves nothing to list hides the window at
  once, and so does a key that starts another composition while the old
  one's list is up, or that ends a conversion: no list stays on screen for
  text that is gone, and a timer that finds the composition gone draws
  nothing.
* **Keys before the list is drawn.** Tab, ↓, Enter and the digits work on
  the suggestions the state machine holds, whether or not they have been
  drawn yet.
* **An application that never delivers the timer** (its message loop
  fetches only its own window's messages): the first key after the list
  has waited 100 ms draws it itself, as before.

The price is that the list appears a moment after the composition: one
tick of Windows' timer, which is 10 ms at least and about 16 ms at Windows'
default timer resolution. Under typing faster than the application handles
keys, it appears when the keys stop. The DLL measures the delay
(`list_wait`): 16.6 ms on average in the runs below.

**Measured.** The probe timed keys from outside the DLL through main's text
service (`base`, at 9f493f8) and this one (`this`), alternately on one
runner (AMD family 25 model 1, CI run 48724425633): twelve runs in the
order base, this, this, base, three times over, each typing twelve words
into a rich edit and a plain edit control twice, at one key every 40 ms and
as bursts ([ci.md](ci.md#key-handling-in-the-windows-text-service) says
how). In the rich edit control the time is the framework handing the key
down (`ITfKeystrokeMgr`); in the plain edit control, which takes its keys
through IMM32, it is from putting the key into the input queue until it has
been handled. Microseconds, single keys pooled over the six runs of each
build; "blocks" is `this` minus `base` within each group of four
neighbouring runs:

| Keys | `base` p50 | p95 | `this` p50 | p95 | blocks, p50 |
|---|---:|---:|---:|---:|---|
| rich edit, letters with the list on screen | 2,344 | 4,023 | 1,706 | 2,820 | −527, −516, −780 |
| rich edit, letters without a list | 1,610 | 2,710 | 1,612 | 2,652 | +22, +14, +9 |
| rich edit, Enter | 2,318 | 4,023 | 2,339 | 3,832 | +42, −10, −53 |
| rich edit, letters in a burst | 1,844 | 3,276 | 1,478 | 2,441 | −188, −214, −342 |
| plain edit, letters with the list on screen | 1,107 | 1,860 | 619 | 980 | −501, −454, −558 |
| plain edit, letters without a list | 712 | 3,412 | 692 | 3,433 | −12, −12, −6 |
| plain edit, Enter | 4,859 | 8,315 | 4,945 | 8,584 | −16, +52, −56 |
| plain edit, letters in a burst | 2,837 | 6,617 | 374 | 2,640 | −2,284, −2,460, −3,404 |

What the numbers show, on that runner:

* A key that shows the list is handled 0.5 to 0.6 ms sooner at the median
  and about 1 ms sooner at the 95th percentile, in both controls. Every
  block agrees, and in the plain edit control even the slowest run of
  `this` is faster than the fastest of `base`. Keys that show the list now
  take about what keys without one take.
* Keys without a list and Enter: no difference. The blocks differ by tens
  of microseconds either way, where the runs of one build spread over 166
  to 1,941 µs at the median.
* Bursts gain most in the plain edit control (2.8 ms → 0.4 ms at the
  median), where `base` moved and repainted the window at every key with
  nothing painted in between.
* The work moved; it did not go away. Counting the time the thread was
  busy until the next key (painting, and now the list's timer), a letter
  with the list costs 2,984 µs (`base`) against 3,063 µs (`this`) in the
  rich edit control and 3,262 against 2,760 µs in the plain one, at the
  median. The timer's own work took 657 µs on average, its edit session
  included. The list was drawn 6,996 times in `base` and 1,691 times in
  `this` (773 of them a repaint in place), with 9,954 against 7,518 edit
  sessions. No key had to draw the list because the timer was late
  (`lists_late` 0).

What they cannot show: a difference smaller than the spread between runs
(both builds drifted by about a third from the first runs to the last);
other processors, displays and applications; the framework's path from a
real key press to the keystroke manager (in the rich edit control the probe
calls it directly); and whether anyone can see the list come about 16 ms
after the text, or feel any of this. No person has typed with it.

### Quality: is what the user wants in the list?

`tsubame bench suggest` uses the dev half of the KNB corpus
([evaluation.md](evaluation.md)). It plays each of its 39 authors as a
user, going through their sentences in the order they were written. For
each sentence:

1. Before the sentence is committed, each of its phrases is typed one at
   a time, kana by kana.
2. After every kana but the last, the bench checks whether the
   suggestions hold the whole phrase, or a beginning of the phrase that
   is longer than what was typed.
3. The author's text is committed, which adds it to the history.

No phrase is ever looked for in a history that holds its own sentence.
There is no timing in this bench, so the result is the same on every
machine. CI runs it and fails if fewer than 22% of phrases are offered
whole before their last kana.

The held-out half was not used, and is not used by CI for this.

Result (CI run 48659558466): 14,294 phrases from 2,167 sentences. 25
sentences were skipped because the dictionaries cannot spell them. Five
suggestions were shown.

| Kana typed | Phrases longer than that | System dictionary alone: whole phrase / a beginning | Every source: whole phrase / a beginning |
|---|---|---|---|
| 1 | 14,294 | 0.0% / 0.0% | 9.3% / 15.0% |
| 2 | 13,297 | 11.2% / 43.4% | 18.4% / 48.2% |
| 3 | 10,854 | 12.9% / 44.3% | 18.9% / 49.0% |
| 4 | 7,403 | 6.1% / 28.2% | 11.4% / 32.1% |
| 5 | 4,793 | 4.3% / 23.4% | 8.3% / 26.8% |

* **Offered whole before the last kana:** 15.9% of phrases with the
  system dictionary alone, 24.2% with every source.
* **Kana a user would not have typed**, by taking the whole phrase the
  first time it was offered: 5.1% and 10.2% of all phrase kana.
* **Where the phrase first came from**, with every source: the history in
  47.1% of cases, the system dictionary in 52.9%. The simulated users
  have no user dictionary.
* **By how much the user had typed before** (whole phrase offered before
  its last kana, every source): 21.4% with 0–9 earlier sentences, 23.4%
  with 10–49, 24.7% with 50–199, 30.7% with 200 or more. The system
  dictionary alone stays between 15% and 17%.

What this measure cannot tell:

* Whether a person would look at the list and take what is there. Taking
  a suggestion costs a glance and two keys, and the bench does not charge
  for either.
* How people split their typing into compositions. Here every phrase is a
  composition of its own, but many people type several phrases before
  converting. The history then suggests only at the start of a
  composition.
* Anything beyond the blog posts by university students in the KNB
  corpus: their topics, and the size of their vocabulary.
* What a history built over months looks like. The longest simulated user
  wrote a few hundred sentences.
* How it compares with Microsoft IME or Google Japanese Input. They were
  not measured.

## Not built

* **Continuations from the neural model** (the next few words, as a
  language model would guess them). They would take:
  * a generation step in the inference process: today it only scores
    candidates the dictionary lane offers;
  * a time budget per keystroke, with the result pushed as an update the
    way verified conversions already are;
  * a rule for when a guess is good enough to show;
  * a measure like the one above for continuations longer than a phrase.

  The model runs in its own process and the protocol already carries
  pushed updates. The list could take continuations without changing
  shape.
* **Suggestions with nothing typed**, after a commit. Mozc does this on
  Android only, and Microsoft IME is not confirmed to do it.
* **Dates, times and conversions** (`きょう` → today's date) as
  suggestions. Microsoft IME offers them (sec.). The candidate-rewriting
  stage now makes them as candidates
  ([special-conversions.md](special-conversions.md)). Offering them in this
  list would take asking that stage about the reading at each key, within
  the keystroke's budget. They would still never be recorded in the
  history.
* **Presentation mode**, which hides suggestions for a while without
  changing the setting.
* **An × button** on an entry. Only Ctrl+Delete removes one.

## What is verified, and what is not

Verified:

* **Core.** Tests cover:
  * the order of the sources, the limits, pending keys, and the private
    and learning-off rules (`crates/tsubame-core/src/convert/suggest.rs`);
  * that a reconversion records nothing unchanged and only the changed
    phrase when changed, and that Ctrl+Z takes it back (same file);
  * the history's ranking, eviction, file format and damage handling
    (`user/history.rs`);
  * the dictionary's prefix search (`dict/predict.rs`).
* **Engine host** (`crates/tsubame-host/tests/suggest.rs`). Tests run a
  real host process and check:
  * that suggestions come with each composition only when asked for;
  * that none come under secure input, nor while private mode is on,
    and that nothing committed in private mode is recorded, in memory or
    in the file;
  * that a committed suggestion is learned and recorded;
  * the settings, forgetting one entry, clearing, and that clearing
    learning clears the history;
  * that the settings survive a restart;
  * that a reconversion is recorded only where the user changed it, and
    that nothing of the rest reaches the history file;
  * that a frontend of protocol version 5 is refused the suggestion
    requests and keeps its connection.
  * on the endpoint for sandboxed applications
    (`crates/tsubame-host/tests/sandboxed.rs`), that no suggestions come,
    that the suggestion requests are refused, and that a commit there
    records nothing, while the same commit from an ordinary connection is
    recorded; and that a frontend's link that asks every connection for
    suggestions still connects there, without them.
* **Sandboxed sessions, fuzzed.** The `sandboxed_session` fuzz target
  checks after every input that no suggestion reached the sandbox and that
  the history has as many entries as before.
* **Frontend state machine** (`crates/tsubame-frontend/tests/suggestions.rs`).
  Tests check every key in the table above against a fake engine. Against
  a real host that is stopped, started held while loading and released,
  they check that no list is shown while keys wait for it, that the list
  comes back from the new host, and that an Enter that waited commits what
  was typed.
* **Windows.** The probe on the CI runner checks, in a rich-edit control
  and a plain edit control, that:
  * typing `arigatou` shows the list without Space;
  * Tab enters the list;
  * Enter commits a suggestion that differs from what was typed;
  * the list closes;
  * in a field with the private input scope, nothing is suggested;
  * with private mode switched on through the host, as the settings
    window does, typing shows no list. Where the host keeps no user data
    (the elevated runs) private mode cannot be switched, and the check is
    noted as skipped;
  * the list is drawn after the keys: no key of a burst draws the list
    itself, and a burst with no timer or painting in between draws
    nothing while its keys are handled and the list once after it; Tab
    and Enter in the same burst commit a suggestion that was never drawn;
    a composition ended by Escape or by a focus change before the timer
    goes off gets no list; and where no message comes for 150 ms, the next
    key draws the list itself. The checks go by the text service's
    counters; where the timer went off between keys handed over through
    the input queue, the attempt is repeated;
  * in the rich edit control, the list follows the text when the
    control's margin grows and when the control moves in its window.

  It also takes a screenshot of the list. In an AppContainer and at low
  integrity, it checks that the suggestion requests are refused, that
  typing through the text service shows no list, and that the history has
  as many entries afterwards.

Not verified:

* Whether the list is readable, placed well on screen, and comfortable to
  use. Nobody has looked at it except through that screenshot.
* Ctrl+Delete and the history in a real application. The probe switches
  learning off while it types, which also switches the history off, so it
  sees dictionary suggestions only.
* Screen readers, high contrast, and several monitors.
* Whether the list coming a moment after the text can be seen or felt,
  and how it behaves in real programs: scrolling and resizing while it is
  up (the probe moves a control and changes a margin, in one rich edit
  control), and programs whose message loop does not deliver the timer
  (the probe stands in for one by handling no message).
* Anything on macOS. The macOS input method, work in progress, shows the
  suggestions in its candidate window; nothing has been tried there.
