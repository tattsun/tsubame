# Reconversion (再変換)

Text that was committed some time ago, by tsubame or by anything else, can be
made a conversion again: select it, press 変換, and it is back as if it had
just been typed and converted, with its phrases, the candidate list and
everything else a conversion has.

## What the user does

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
  unchanged. Like any composition, it can also be committed at any point.
* **In direct input** 変換 switches Japanese input on. If something is
  selected, that is reconverted too. A caret alone is left alone, so that
  変換 in direct input keeps meaning "switch on".
* **While something is being composed**, 変換 converts it, as always.
* **On Windows an application can ask** for a reconversion (a menu item of its
  own) through the framework's reconversion function, which tsubame offers. It
  then behaves as if the user had pressed 変換.
* **On the Mac** the same happens with Ctrl+Shift+R. The input method asks the
  application for the selection and the text around it, and does nothing if
  it gets none, or values that cannot be right
  ([macos-frontend.md](macos-frontend.md#the-input-method)).

The key is a line of the key table
([windows-frontend.md](windows-frontend.md#key-tables)): `Reconvert` (with
nothing typed, or from direct input, where a caret alone is reconverted too)
and `IMEOnAndReconvertSelection` (変換 in direct input, as above).

| Key table | Keys that reconvert |
| --- | --- |
| Microsoft IME's (the default on Windows) | 変換; Ctrl with the あ (ImeOn) key of newer keyboards |
| ATOK's | Shift+変換; Ctrl with the あ key |
| Kotoeri's (the default on the Mac) | Ctrl+Shift+R |

Nothing happens (the key does nothing visible) in these cases:

* in a password field, where the key goes to the application as it is;
* for a selection over a line break or an embedded object (a picture);
* for text longer than 256 characters;
* for text the application does not show to input methods. On Windows these
  are the programs that use the older input method interface (IMM32): the
  framework gives tsubame a document with only what is being composed;
* with an engine host older than protocol version 4.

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

Kana are their own reading. Latin letters and digits pass through as typed.
Anything no dictionary writes (a rare kanji, a symbol, an emoji) passes
through as itself, and converts back to itself.

The system dictionary's words are found through an index in the compiled
dictionary (`RVRS`). Without it, reconversion reads only kana, symbols and the
user's own words, and passes every kanji through.

The reading then becomes the session's reading. The text is split into
phrases as the converter would split it, each written exactly as in the
document, so what the user sees is unchanged until they change it. Every
word reverse lookup uses is one the converter can write, so this split
always exists.

### Measured

`tsubame bench reverse` reads the text of every item of the KNB corpus's dev
half ([evaluation.md](evaluation.md)) back and compares it with the reading
its author typed. With tsubame 0.5.2, in CI on a GitHub runner (AMD EPYC
9V74):

| | |
|---|---|
| Readings exactly right | **85.3%** (1,848 of 2,167; 95% interval 83.7–86.7) |
| Character errors | 0.99% (747 in 75,640 characters of reading) |
| Reverse lookup, per item | p50 84 µs, p95 227 µs, max 531 µs |
| Whole reconversion (lookup, lattice, phrases) | p50 126 µs, p95 366 µs, max 892 µs |

So about one item in seven gets a reading that differs somewhere from the
author's, though only about 1% of the characters are wrong. Some of the
differences are readings that are also right (`今日` as `こんにち`). A wrong
reading gives wrong candidates for that phrase; the user sees the reading
(Escape twice) and can fix it by typing. CI fails below 82%.

### The protocol

One request and its reply: `RECONVERT` and `RECONVERSION`
([ipc-protocol.md](ipc-protocol.md)).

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
* **In a field that says it is private** (on Windows, a private browser
  window's) the host is in secure input. Reconversion works there, nothing
  is learned, and the text before the selection is not used. On macOS such a
  window is not recognised; [private mode](user-data.md#private-mode) is for
  that, and treats a reconversion the same way.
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
between what the host was given and what becomes the composition. The
document stays locked while the host answers, which the text service's call
deadline (100 ms) bounds.

* **The text is cut before the host sees it.** U+FFFC (an embedded object),
  U+FFFD (what a broken surrogate reads as) and the Unicode line and
  paragraph separators end the text like a line break. So they can never be
  part of a reconversion, and writing the text back cannot destroy an
  object.
* **The reconversion function** (`ITfFnReconversion`) is registered with
  the framework through a function provider (`ITfSourceSingle`).
  * `QueryRange` answers without reading the document. It returns the
    range it was given, or "no" while something is composed, outside the
    focused document, in a transitory document (a program behind the
    compatibility layer), or where nothing may be composed.
  * `Reconvert` requests the same edit session as the key, for the given
    range. After a "yes" from `QueryRange` it may still find nothing to take,
    and then does nothing.
  * `GetReconversion`, for applications that draw their own list, returns
    `E_NOTIMPL`: tsubame shows its own window.

CI's probe checks the following in a rich edit control
([windows-testing.md](windows-testing.md) has what to try by hand): a
selection and a caret, Escape back to the original, a changed phrase, direct
input, an application's request, that a cancelled or unchanged reconversion
teaches nothing, and the formatting below. In a plain edit control and in
password fields it checks that nothing is reconverted and the text stays as
it is.

### Formatting and undo

When a text service writes text, the application decides which format it
gets; the framework has no way for a text service to write formatting. A
rich edit control gives replacement text the format of the first character
it replaces. If the composition wrote the whole selection over itself, the
selection would take the format of its first character even when the user
changed nothing. So tsubame writes as little as it can:

* **Nothing is written while the composition reads as the document.**
  Starting it, the candidate list, moving between phrases, committing it
  unchanged: none of these writes anything. The framework allows a
  composition over existing text.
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
  (`tsubame-tsf/src/diff.rs`). Where no such split exists (after the user has
  typed into the reading, for example), the changed stretch is one write and
  takes the format of its first character.

Nothing else in the framework helps there: a rich edit control does not hand
out formatted text (`GetFormattedText`), takes embedded objects from a text
service only with an option that is off by default, and ignores
`TF_ST_CORRECTION`.

**Undo.** The framework gives a text service no way to make an undo step;
what lands in the history is the application's decision. In a rich edit
control:

* a reconversion committed unchanged, or cancelled through the reading,
  leaves the undo history as it was;
* a reconversion committed with a phrase changed for one of the same length
  is **not recorded**: Ctrl+Z does not bring the original back, and takes back
  the edit made before it instead;
* one that makes the text longer is recorded only in part: one Ctrl+Z removes
  the added characters alone, and the edits before the reconversion can no
  longer be undone.

## Limits

* **The reading is a guess**, right for 85% of the dev set's sentences as a
  whole. A wrong one is visible only as odd candidates until the user
  looks at the reading.
* **Formatting is the application's.** One that formats written text by
  another rule than the rich edit control (for example like the character
  before it) can lose formatting where the reading was shown.
* **A changed reconversion may not be undone with Ctrl+Z** (above).
* **At a caret, which phrase is taken** depends on how the converter splits
  the surrounding text.
