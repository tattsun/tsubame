# Reconversion (再変換)

Text that was committed some time ago, by tsubame or by anything else, can
be made a conversion again: select it, press 変換, and it is back as if it
had just been typed and converted, with its phrases, the candidate list and
everything else a conversion has. This is what Microsoft IME and Google
Japanese Input do with the same key, and what a Japanese typist uses to fix
a word they notice later.

> **Status.** The engine, the protocol (version 4) and the Windows frontend
> have it. The macOS input method, work in progress, passes the request on
> and reads the text around the selection, but nothing has tried it there
> yet ([macos-frontend.md](macos-frontend.md)). **No person has used it**: what is
> known comes from tests and from an automated probe on a CI runner (below).
> The design, the code, the tests and this document were written by an AI
> model, which also ran the checks reported here.

## What the user does

On Windows:

* **A selection and 変換.** The selection becomes the conversion. It reads
  exactly like the document until the user changes something. The list of
  the first phrase's candidates is open. From here everything works as in
  any conversion: ← → between phrases, Shift+← → to resize one, Space and
  ↓ for other candidates, F6 to F10, Enter to commit.
* **Only a caret and 変換.** The phrase (文節) at the caret is taken:
  * inside a phrase, that phrase;
  * between two phrases, the one before, unless it is only punctuation or
    symbols and the one after is not;
  * at the start of a line, the one after.
* **Escape** steps back one level at a time: the list closes; the reading
  shows in kana, as if it had just been typed; the original text is back,
  unchanged. Like any composition, it can also be committed at any
  point.
* **In direct input** 変換 switches Japanese input on, as before. If
  something is selected, that is reconverted too. A caret alone is left
  alone, so that 変換 in direct input keeps meaning "switch on".
* **While something is being composed**, 変換 converts it, as always.
* **An application can ask** for a reconversion (a menu item of its own)
  through the framework's reconversion function, which tsubame offers. It
  then behaves as if the user had pressed 変換.
* The key is a line of the key table: `Reconvert` (with nothing typed, or
  from direct input, where a caret alone is reconverted too) and
  `IMEOnAndReconvertSelection` (変換 in direct input, as above). Microsoft
  IME's template also has Ctrl with the ImeOn (あ) key of newer keyboards,
  and so does the default preset. The ATOK preset has Shift+変換, as in
  Microsoft's ATOK template and Google Japanese Input's ATOK table, the
  Kotoeri preset Ctrl+Shift+R
  ([windows-frontend.md](windows-frontend.md#key-tables)).

Nothing happens (the key does nothing visible) in these cases:

* in a password field, where the key goes to the application as it is;
* for a selection over a line break or an embedded object (a picture);
* for text longer than 256 characters;
* for text the application does not show to input methods;
* with an engine host older than protocol version 4.

## What the others do

What could be found, with sources (the keys are those of
[parity.md](parity.md#sources); `Z` paths are in the Mozc source at commit
`2b9916d`). Nobody tried either product for this.

| | Microsoft IME | Google Japanese Input / Mozc | tsubame |
|---|---|---|---|
| Key | 変換; Ctrl+あ; Windows key + / (M-ime-support, M-shortcuts) | 変換 in direct input and with nothing composed (`data/keymap/ms-ime.tsv`); Ctrl+Shift+R and かな twice on macOS | 変換 in the same states; Windows key + / not tried |
| A selection | "reconversion"; the pages name the key and say nothing about what it takes (M-ime-support, M-shortcuts) | reconverted as it is, nothing added around it (`win32/tip/tip_surrounding_text.cc`) | reconverted as it is |
| Only a caret | the phrase at the caret, according to a press article (m-madonomori-reconversion); nothing official found | nothing is reconverted; the input method is switched on ("people expect IME will be turned on even when the reconversion does nothing", `win32/tip/tip_edit_session.cc`) | the phrase at the caret |
| Escape | ❓ not documented | first Escape: back to the reading; second: the original text is committed again (`session/session.cc`, `TryCancelConvertReverse`) | first: the list closes (as in any tsubame conversion); second: the reading; third: the original text |
| An application asks (`ITfFnReconversion`) | ❓ | `QueryRange` returns the range unchanged, or "no" if it has a composition or an embedded object; `GetReconversion` returns the candidates; `Reconvert` reconverts (`win32/tip/tip_reconvert_function.cc`) | `QueryRange` returns the range unchanged, or "no" while composing, outside the focused document, in a program behind the compatibility layer, or where nothing may be composed (a password field); `GetReconversion` is not implemented; `Reconvert` reconverts, a caret included. On the CI runner the system's function provider passed both calls on to tsubame |
| Programs that use the older input method interface (IMM32) | ❓ | sends the program the older interface's reconversion request itself (`win32/base/imm_reconvert_string.cc`) | not done |
| How the reading is found | ❓ | a reverse conversion over the text, at most 600 bytes (`converter/reverse_converter.cc`, `converter/immutable_converter.cc`) | a reverse lattice over the text, at most 256 characters (below) |
| The formatting of what is taken (rich editors) | ❓ | the composition text is written over it at every update, and the result only if it differs (`win32/tip/tip_edit_session_impl.cc`); what that does to formatting is not known | written only where the user changes it, character over character; kept in the CI probe's rich edit control (below) |
| What is learned | ❓ | nothing special found; cancelling commits the original text without learning (`session/session.cc`) | only what the user changed (below) |

Where tsubame differs, and why:

* **A caret takes the phrase there**, as the article says Microsoft IME
  does. Mozc's "selection or nothing" is the narrower behaviour. A user of
  either can still select first.
* **Three Escapes, not two.** tsubame's first Escape closes the candidate
  list in every conversion. A reconversion opens with the list showing, so
  it takes one more Escape than Mozc to get back to the original.
* **No candidates for applications that draw their own**
  (`GetReconversion`). tsubame shows its own window and has no candidate
  list object to hand out yet.
* **Nothing for IMM32 programs.** Mozc reaches them by sending the program
  the older interface's reconversion request. tsubame does not. In those
  programs the framework gives the text service a *transitory* document,
  which holds what is being composed and not the program's text, so
  tsubame does not read it, and the key does nothing (see
  [On Windows](#on-windows)).

What remains unconfirmed: everything in the Microsoft IME column beyond
"変換 and Windows key + / reconvert" (M-ime-support and M-shortcuts say no more, and the
caret behaviour rests on one press article); how Windows key + / reaches an
input method; whether Windows' compatibility layer turns an IMM32
program's reconversion request into a call to the text service's
reconversion function (no Microsoft document says so; Mozc's code suggests
it does not rely on it).

## How it works

### The reading: reverse lookup

The engine finds the reading the way it finds a spelling, with the roles
swapped (`tsubame-core/src/reverse`):

* It builds a lattice over the written text. Every word of the system
  dictionary, the user dictionary and the learned words that is written
  like a stretch of the text is an edge carrying that word's reading.
* It takes the cheapest path under the converter's own costs: word costs,
  what was learned, and the connection costs between word classes.
* The reading of `行って` therefore depends on what follows it, as its
  spelling does when converting.

Some text is not looked up:

* Kana are their own reading.
* Latin letters and digits pass through as typed (`Windows` stays
  `Windows`).
* Anything no dictionary writes (a rare kanji, a symbol, an emoji) passes
  through as itself, and converts back to itself.

The system dictionary's words are found through an index that `tsubame
dict build` adds to the compiled dictionary (3.3 MiB, `RVRS`). A dictionary
built before that has no index; reconversion then reads only kana,
symbols and the user's own words, and passes every kanji through.

The reading then becomes the session's reading. The text is split into
phrases as the converter would split it, each written exactly as in the
document, so what the user sees is unchanged until they change it. Every
word reverse lookup uses is one the converter can write, so this split
always exists. Tests on a small dictionary check this, and the benchmark
below counts the exceptions with the real one (none on the dev set).

### Measured

On the development half of the KNB corpus evaluation set
([evaluation.md](evaluation.md)), reading every item's text back and
comparing with the reading its author typed. **Only the dev half was
used**, during development and in CI; the held-out half was never run for
this. From CI's `accuracy + latency benchmarks` job, which runs `tsubame
bench reverse` on every pull request and fails below 82%. The run quoted
was on an `AMD EPYC 7763` with 4 logical cores:

| | |
|---|---|
| Readings exactly right | **85.3%** (1,848 of 2,167; 95% interval 83.7–86.7) |
| Character errors | 0.99% (752 in 75,640 characters of reading) |
| Passed through | 1,382 Latin letters and digits, 974 other characters |
| Reverse lookup, per item | p50 93 µs, p95 249 µs, max 570 µs |
| Whole reconversion (lookup, lattice, phrases) | p50 154 µs, p95 461 µs, max 1.08 ms |

These are timings of one shared runner; expect them to move between
runs. What a user sees costs more than this: the request travels to the
host and back, and the frontend reads the document. On Windows those add
little next to a keystroke (see [windows-frontend.md](windows-frontend.md)),
but they were not measured separately.

What the 85% means: about one item in seven gets a reading that differs
somewhere from the author's, but only about 1% of the characters are
wrong. The misses were not sorted into kinds. Some are surely readings
that are also right (`今日` as `こんにち`), others wrong. A wrong reading
gives wrong candidates for that phrase. The user then sees the reading
(Escape twice) and can fix it by typing.

### The protocol

One request and its reply, new in protocol version 4: `RECONVERT` and
`RECONVERSION` ([ipc-protocol.md](ipc-protocol.md)).

* The frontend sends a stretch of the line around the selection (at most
  64 characters on each side, within the line) and where the selection is
  in it.
* The host answers with what it took (the selection, or the phrase at the
  caret) in phrases, and makes it the connection's composition.
* `COMMIT` or `CANCEL` end it as they end any composition, with what is
  said below about learning.

### What is learned, and what is kept

The selected text of an application is as private as what the user types,
and it may not be the user's own writing at all:

* **Nothing is learned from the text as it was.** Committing a
  reconversion unchanged teaches nothing, and neither does cancelling it.
* **Where the user changed something**, only the stretches they changed
  teach, each as if it had been typed and corrected on its own.
* **The input history** that suggestions come from
  ([suggestions.md](suggestions.md#the-input-history)) follows the same
  rule. An unchanged or cancelled reconversion records nothing. A changed
  one records only the phrases (文節) the user changed. Once the user types
  into it, it is their composition and is recorded like any commit.
* **The text before the selection** is used as left context, as for typed
  text.
* **After a cancel**, the original text is in the document again, and the
  host's left context gets it as if it had been committed.
* **In a field that says it is private** (a private browser window) the
  host is in secure input. Reconversion works there, nothing is learned,
  and the text before the selection is not used.
* **In a password field** nothing is read at all: the key is not
  tsubame's.
* **In a sandboxed application** on Windows (a Store application, the
  Start menu's search box) reconversion works, and its commit teaches
  nothing, like every commit there; the reading it finds is held to the
  shorter limit of a sandboxed connection
  ([ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection)).
* **If the connection to the host is lost** during a reconversion, the
  frontend tells the new host to cancel rather than commit, so nothing is
  learned from it.
* **The text is not logged, and not written to disk** except as the
  phrases the user changed, in the learning data and the input history
  (above). It travels to the host over the same local channel as typed
  text, and the host holds the original only while the reconversion
  lasts.
* **What is printed for debugging** shows sizes, never the text: the
  request, the reply, the frontend's structures, the Windows layer's.

## On Windows

The 変換 key does all its work in one read-write edit session:

1. Bring the document up to date (anything committed before is in).
2. Read the selection and up to 128 UTF-16 units on each side.
3. Ask the host through the state machine.
4. Start a composition over exactly the characters the host took, after
   checking that they are still the text that was read. Nothing is
   written: the composition is made of the document's own characters.

Because it is one session, the application cannot change the document
between what the host was given and what becomes the composition.

From then on tsubame writes only what the user changes, character over
character where it can, so that the text keeps its formatting (see
[Formatting and undo](#formatting-and-undo)).

* **The text is cut before the host sees it.** U+FFFC (an embedded object),
  U+FFFD (what a broken surrogate reads as) and the Unicode line and
  paragraph separators end the text like a line break. So they can never be
  part of a reconversion, and writing the text back cannot destroy an
  object.
* **The reconversion function** (`ITfFnReconversion`) is registered with
  the framework through a function provider (`ITfSourceSingle`), as the
  documentation says a text service does (P-itffnreconversion) and as Mozc does.
  * `QueryRange` answers without reading the document. It returns the
    range it was given, or "no" while something is composed, outside the
    focused document, in a transitory document (a program behind the
    compatibility layer), or where nothing may be composed.
  * `Reconvert` requests the same edit session as the key, for the given
    range.
  * `GetReconversion` returns `E_NOTIMPL`.

### Formatting and undo

When a text service writes text, the application decides which format it
gets; the framework has no way for a text service to write formatting. A
rich edit control gives replacement text the format of the first character
it replaces (Microsoft documents this for `EM_REPLACESEL`, P-writing-over-text, and the CI
probe sees the same for what a text service writes). Until this was
changed, the composition wrote the whole selection over itself as soon as
it started, so the selection took the format of its first character even
when the user changed nothing or cancelled, and Ctrl+Z could not bring it
back (measured by the CI probe in PR #26).

What tsubame does now:

* **Nothing is written while the composition reads as the document.**
  Starting it, the candidate list, moving between phrases, committing it
  unchanged: none of these writes anything. The framework allows a
  composition over existing text: its range "specifies the text that the
  composition initially covers" (P-writing-over-text).
* **Only what changes is written.** Another candidate for one phrase writes
  only the characters that differ (`日本語を話す` to `日本語を離す` writes `離`
  over `話`); the rest keeps its format.
* **Character over character.** When the reading is shown (Escape twice),
  each character of the text is replaced by the stretch of the reading that
  stands for it; when the original comes back (Escape once more), each
  character replaces its stretch again. In a control that gives replaced
  text the format of what it replaces, every character gets its own format
  back. The split is not the true reading of each character, only one that
  gives every character a stretch: kana of the text stand for themselves,
  every other character takes at least one character of the reading
  (`tsubame-tsf/src/diff.rs`, tested on every platform against a model of
  such a control). Where no such split exists (after the user has typed
  into the reading, for example), the changed stretch is one write and takes
  the format of its first character.

Tried in the probe's rich edit control, through an edit session of the
probe's own, and of no help:

* `ITfRange::GetFormattedText`, to keep the formatted text as a data object
  and put it back later: `E_NOTIMPL`, which the documentation allows ("The
  context owner does not support exporting formatted text", P-writing-over-text).
* `ITfRange::InsertEmbedded`, to put it back: it inserts an *embedded
  object* (a U+FFFC placeholder with a data object), not formatted text, and
  a rich edit control takes embedded objects from a text service only with
  an option that is off by default (`SES_CTFALLOWEMBED`, P-writing-over-text). There was
  nothing to put back anyway.
* `TF_ST_CORRECTION` on `SetText`, which the documentation says keeps
  "original text properties" (the framework's, P-writing-over-text): the text still took
  the format of its first character.

**Undo.** The framework gives a text service no way to make an undo step;
what lands in the history is the application's decision. In the probe's
rich edit control (undoing with `EM_UNDO`, what Ctrl+Z does there):

* a reconversion committed unchanged, or cancelled through the reading,
  adds nothing to the undo history and leaves what was there: the next
  Ctrl+Z takes back the edit made before the reconversion, and nothing
  else;
* a reconversion committed with a phrase changed for one of the same
  length is **not recorded at all**: Ctrl+Z cannot bring the original
  back, and takes back the edit made before it instead. The same control
  does record an ordinary typed word as one step;
* one that makes the text longer is **recorded only in part**: with `話す`
  written as `ハナス` (F7), one Ctrl+Z removed the added `ス` alone and left
  `ハナ`, which was never in the document, and the edit made before the
  reconversion could no longer be undone (a note of the probe's,
  `reconvert-changed-longer-undo`, not a check). A change that makes the
  text shorter was not tried, nor how the version before this change fared
  here;
* a text service's write outside a composition is not recorded either.

Why the control leaves a changed reconversion out could not be found in
its documentation, and nothing the framework offers a text service changes
it. What others do, from their sources, **not tried**:

* Mozc (Google Japanese Input) starts its composition where the framework
  says text would be inserted at the selection, and writes the whole
  composition text into it with `SetText` at every update
  (`win32/tip/tip_edit_session_impl.cc`, `CreateComposition`,
  `UpdateComposition`). On commit it writes only if the composition does
  not already begin with the result (`CommitText`). Its cancel goes
  through the reading too (`session/session.cc`,
  `TryCancelConvertReverse`). Read this way, Google Japanese Input writes
  the reconverted text when it shows it; what that does to formatting
  nobody has looked at.
* Microsoft's sample input method (SampleIME, P-sampleime) has no reconversion; it
  writes composition text with no flags, without comparing first (P-writing-over-text).
* Microsoft IME: unknown. How a person can compare the three in WordPad or
  Word is in [windows-testing.md](windows-testing.md#formatting-after-a-reconversion).

**What the CI probe found** (automation on a Windows Server 2025 runner,
three runs: 64-bit at medium integrity, 64-bit and 32-bit elevated):

* In a rich edit control, which implements the framework itself, all of
  these work:
  * a selection with 変換, with the list open, Escape to the reading and
    to the original;
  * another candidate replacing exactly the selection;
  * a caret inside `日本語を話す`, taking `日本語を` and not `話す`;
  * 変換 in direct input, which switches on and reconverts a selection,
    and leaves a caret alone;
  * an application's `QueryRange` and `Reconvert` through tsubame's
    function provider, **and through the system's** (Windows passed both
    calls on to tsubame);
  * learning on, a cancelled and an unchanged reconversion, and the count
    of things learned staying the same;
  * `日本語を話す` with bold and italic characters in both phrases and a
    letter typed after it: committed unchanged, and cancelled through the
    reading, every character has its format as before and the undo history
    is as before; committed with the second phrase changed, the first phrase
    and the letter keep theirs (above, [Formatting and undo](#formatting-and-undo)).
* In a plain edit control (behind the compatibility layer) nothing is
  reconverted and nothing changes, by the key or by the application's
  request.
* In a password edit control and in a field with the password input scope,
  変換 never reached tsubame's reconversion.

What it cannot show: what a person sees (the probe reads the text and
tsubame's counters, not the screen);
Windows key + /, which the probe does not press; any real application, and
so any editor that formats written text differently from the rich edit
control (Word, for one, is not that control); formatting other than bold
and italic; ARM64. What a person should try is in
[windows-testing.md](windows-testing.md).

## Weak points

* **The reading is a guess**, right for 85% of the dev set's sentences as a
  whole. A wrong one is visible only as odd candidates until the user
  looks at the reading.
* **Formatting is the application's.** tsubame writes only what changes,
  character over character, which in the probe's rich edit control keeps
  every character's format through a cancel and an unchanged commit, and
  keeps the untouched phrases of a change. A changed character takes the
  format the application gives it. An application that formats written
  text by another rule (for example the character before it) can still
  lose formatting where the reading was shown. Untried outside the probe.
* **A changed reconversion cannot be undone** in the probe's rich edit
  control: the control records no undo step for a change of the same
  length, and for a longer one only the added characters, which one
  Ctrl+Z removes on their own, leaving text that was never there, while
  the history before it is lost (above). Nothing the framework offers a
  text service changes that.
* **`QueryRange` says "yes" without reading.** An application can be told
  yes, and then `Reconvert` finds nothing to take and does nothing.
* **The host is asked inside the edit session.** The application's
  document stays locked while the host answers. That is bounded by the
  text service's call deadline (100 ms), and the reconversion takes under a
  millisecond, but a hung host costs the application that much once.
* **At a caret, which phrase is taken** depends on how the converter
  splits the surrounding text, and on a rule for boundaries that was
  chosen here, not copied from anyone.
* **Windows key + /, Office, browsers and IMM32 programs** are untried
  (see the list in [windows-testing.md](windows-testing.md)).
