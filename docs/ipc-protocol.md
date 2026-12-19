# The tsubame IPC protocol, versions 1 to 13

This is the protocol between a *frontend* (the part of tsubame that lives
inside an application: a TSF text service on Windows, an InputMethodKit
client on macOS) and the *engine host* (`tsubame-host`, one long-running
process per user and login session that owns the dictionary and does the
conversion).

The reference implementation is the `tsubame-ipc` crate: `proto` (messages,
codec, framing), `transport` (the local channel and who may use it) and
`client` (what a frontend calls). Who may connect to whom is a separate
document: [ipc-security.md](ipc-security.md).

Everything here is local to one machine. There is no network form of this
protocol and none is planned.

## Shape

* A connection is a byte stream: a Unix domain socket on macOS and Linux, a
  named pipe in byte mode on Windows.
* Both directions carry *frames*. A frame is one message.
* The frontend sends *requests*. Each request gets exactly one *reply* from
  the host, in order. A frontend sends one request at a time.
* The host may also send *updates* at any time, between replies: better
  candidates for a reading it has already answered. Nobody asks for an
  individual update, and the frontend is free to ignore any of them.
* The composition, the left context and the settings belong to the
  connection. Two frontends never see each other's, and a new connection
  starts empty.
* What the connections of a user share is that user's own data, which the
  host keeps: the user dictionary and what commits have taught it
  (version 2). A word added or a preference learned through one connection
  is used in the next conversion on every connection. A *sandboxed*
  connection uses all of it and changes none of it
  ([Sandboxed connections](#sandboxed-connections)).

## Framing

```
frame = length:u32 body
body  = type:u8 seq:u32 payload
```

* All integers are little-endian.
* `length` is the length of `body` in bytes: at least 5, at most 65536. A
  frame outside these bounds is a protocol violation; the receiver closes
  the connection without reading further. The receiver never allocates more
  than the bound for a frame, whatever the length field says.
* `seq` is chosen by the frontend, any value except 0, and echoed in the
  reply. `seq` 0 marks frames the host sends on its own initiative
  (updates).
* A string is `len:u16` followed by `len` bytes of UTF-8. Every string field
  has its own, smaller limit (below). Invalid UTF-8 is a protocol violation.
* A body must be consumed exactly: trailing bytes are a protocol violation.
  Flag bytes must not have unknown bits set.

Decoding is strict on purpose. A peer that sends something the receiver
does not understand is told so (or disconnected); nothing is guessed.

## Handshake and versions

The first request on a connection must be `HELLO`.

```
HELLO      0x01   magic:"TSBM" min_version:u16 max_version:u16
HELLO_ACK  0x81   version:u16 state:u8
```

The host picks the highest version both sides support and uses it for the
rest of the connection, or answers `ERROR VersionUnsupported` and closes.
`state` is the engine state (below), so that a frontend knows at once
whether conversions will work.

This document describes versions 1 to 13. A later version may add message
types, settings and error codes; it does not change the framing or the
handshake, and it does not change what an existing message means. A
frontend that only knows version 1 keeps working against a newer host; a
newer frontend offers a range and gets the best version the host has.

**Version 2** adds the user dictionary, learning from commits, secure
input, and phrases. Everything it adds is marked (2) below. On a connection
that agreed on version 1 those requests are answered with
`ERROR Unsupported` and the connection stays open, whichever side is the
older one: a version 1 host does not know their types, and a version 2 host
refuses them on a version 1 connection. Nothing of version 1 was changed or
removed; the one difference a version 1 frontend can observe is that the
host now learns from its `COMMIT`s (below), if the user has learning on.

**Version 3** adds one request, `NEURAL_STATUS`, marked (3) below: what the
host's neural lane is doing, and why not if it is doing nothing. Nothing
else is new in the messages. What is new is behind an existing switch: a
frontend that has switched late updates on (possible since version 1) now
gets them from a language model, and gets the model's result first in the
candidate lists that follow ([Updates](#updates)). A frontend that leaves
the switch alone is served exactly as before, whatever version it speaks.

**Version 4** adds one request, `RECONVERT`, with its reply
`RECONVERSION`, marked (4) below: text that is already in the document
becomes the composition again (reconversion, 再変換;
[reconversion.md](reconversion.md)). On an older connection it is refused
with `Unsupported` and the connection stays open. Nothing else changed in
the messages. What is new is behind them: a `COMMIT` or `CANCEL` that ends a
reconversion is treated as such (below). Their codes were chosen away from
the next free numbers, which other additions in progress take, so that
those merge without renumbering; a gap in the numbers means nothing.

**Version 5** adds the user's settings: `GET_SETTING` and `SET_SETTING`,
and their reply `SETTING`, marked (5) below. They are new message types in
a block of their own (0x40 and 0xC0), away from the numbers other additions
in progress take; nothing existing was renumbered or changed. On an older
connection they are refused with `Unsupported`, as version 2's requests are
on a version 1 connection.

**Version 6** adds suggestions while typing ([suggestions.md](suggestions.md)),
marked (6) below. It works as follows:

* A connection asks for suggestions with a new setting.
* After that, a keystroke whose composition has suggestions is answered
  with a new reply type, `SUGGESTED`. This is the body of `COMPOSITION`
  with the list after it, so a keystroke stays one round trip.
* A composition without suggestions is still `COMPOSITION`, byte for byte
  as before. A connection that never asks gets nothing new.
* Three new requests edit the input history and count what is in it.
  The user's suggestion settings are settings of version 5, `suggest.*`
  ([user-data.md](user-data.md#settings)), read and changed with
  `GET_SETTING` and `SET_SETTING`.

Nothing existing was renumbered or reshaped. Clients do not send the new
setting or requests on a connection that agreed on an older version. A
host that receives them there answers `ERROR Unsupported` and the
connection stays open. The codes are in a block of their own (0x70 and
0xf0 on), like versions 4 and 5's.

**Version 7** adds live conversion, marked (7) below: the host runs the
display policy ([live-conversion.md](live-conversion.md)) and tells the
frontend what to show, word by word, in the reply to every key and, between
keys, in pushed `DISPLAY` messages. It adds four requests (`LIVE_STATUS`,
`EDIT`, `DECIDE`, `CONVERTING`) and two replies (`LIVE_STATUS`,
`DISPLAY`). Whether live conversion is on, which policy it runs and what
Enter does are settings of version 5 (`live`, `live.preset`,
`live.policy`, `live.enter`; [user-data.md](user-data.md#settings)), not
messages of their own. The reading gets one owner: with `EDIT` the host
keeps the whole reading *and the caret in it*, and the frontend sends what
the user did (a key, Backspace, Delete, a caret move) instead of a new
reading. A frontend that does not use the new requests is served exactly as
before, whether live conversion is on or off.
`DISPLAY` carries the composition's suggestions of version 6 too, so a
live composition keeps its list.

**Version 8** adds one request, `PHRASE_PAGE`, with its reply
`TEXT_PAGE`, marked (8) below: a phrase's list of candidates in pages, so
that a candidate window can go past the 64 that one reply carries. The
first page is exactly what `PHRASE_CANDIDATES` gives, at the same cost;
the host keeps that list for the connection and answers the pages after it
from the rest of the phrase's list, up to 1024 candidates. On an older
connection it is refused with `Unsupported` and the connection stays open;
a frontend then asks with `PHRASE_CANDIDATES` as before, and its list ends
at 64. Nothing existing was renumbered or changed.

**Version 9** adds the lists of what was learned and committed, for the
settings program's page 「覚えたこと」, where the user reads them and
forgets one pair at a time ([user-data.md](user-data.md#seeing-what-was-learned)):
`LIST_LESSONS` and `LIST_HISTORY`, with their replies `LESSON_PAGE` and
`HISTORY_PAGE`, and `FORGET_LESSON`, marked (9) below. A pair of the input
history is forgotten with `FORGET_SUGGESTION` of version 6. These are the
first messages that return what the user typed rather than counts: only
the ordinary endpoint answers them, to a process of the user that could
read the files they come from ([ipc-security.md](ipc-security.md)), and the
sandboxed endpoint refuses them. On an older connection they are refused
with `Unsupported` and the connection stays open; the settings program
then shows the counts only. Nothing existing was renumbered or changed.

**Version 10** adds one flag, marked (10) below: bit 1 of a `DISPLAY`
piece, `unsure`, on a phrase of a live composition that the language model
was unsure of ([live-conversion.md](live-conversion.md#unsure-phrases)).
No message is new. A decoder refuses flag bits it does not know, so the
host sets the bit only on a connection that agreed on version 10 or later;
an older frontend gets the same displays as before, without marks. On a
version 10 connection the host also puts the model's alternative first in
the list of a marked phrase (`PHRASE_CANDIDATES`, and the first page of
`PHRASE_PAGE`), so that it comes right after what is shown. The user turns
the marks off with the setting `live.unsure` of version 5
([user-data.md](user-data.md#settings)).

**Version 11** adds one more flag, marked (11) below: bit 2 of a
`DISPLAY` piece, `model_changed`, on a phrase of a live composition that
the language model wrote differently from the dictionary's draft
([live-conversion.md](live-conversion.md#changed-phrases)). No message is
new. As with version 10, the host sets the bit only on a connection that
agreed on version 11 or later: an older frontend gets the same displays as
before, and a frontend of version 11 that meets an older host gets no
such marks. `live.unsure` does not switch these marks off, and no setting
does.

**Version 12** adds one request, `COMMIT_CHOSEN`, marked (12) below: a
`COMMIT` that says the user chose the text, from the candidates or with a
conversion key. The host learns from it as from `COMMIT`, and counts the
choice: a spelling the user replaced with a choice is not brought back by
the language model, and the one written in its place is held against the
model once it was chosen twice ([learning.md](learning.md#how-sure-a-lesson-is)).
A spelling learned from plain commits only is put first.
A frontend sends it only on a connection that agreed on version 12 or
later, and `COMMIT` otherwise; an older host has only `COMMIT`, and no
lesson is then held against the model. Nothing existing was renumbered
or changed.

**Version 13** adds to `STATUS` what the engine host took away from
itself as it started, marked (13) below: on Windows its privileges and the
mitigation policies it takes ([ipc-security.md](ipc-security.md#the-hosts-own-confinement)),
as it found them in force when it checked from inside. No request is new.
On a connection that agreed on version 13 or later the host answers
`STATUS` with a reply of a new type, `STATUS_PROTECTIONS`: the body of
`STATUS`, then the protections. A decoder refuses bytes after a message's
last field, so on an older connection the reply stays `STATUS`, byte for
byte as before; a frontend of version 13 that meets an older host gets
`STATUS` and knows nothing of the host's protections. A sandboxed
connection always gets `STATUS`. Nothing existing was renumbered or
changed.

If the host does not receive `HELLO` within its handshake timeout (2 s by
default) it closes the connection. Any other frame sent first, of a type
the host knows or not, is answered with `ERROR HandshakeRequired` and the
connection is closed: nothing but `HELLO` can keep a connection open.

## Engine state

```
0 Warming   the host is opening and verifying the dictionary
1 Ready     conversions work
2 Failed    there is no usable dictionary; conversions will not work until
            the host is restarted with one
```

The host accepts connections before the dictionary is loaded. Requests that
need the engine are answered with `ERROR NotReady` while warming and
`ERROR EngineUnavailable` after a failure; the connection stays open.

## Requests

`want` appears in every request that returns candidates:

```
want = candidates:u8 flags:u8
```

`candidates` is how many to return, 0 to 64. Flag bit 0 asks for the
segments of each candidate (how it splits into words); without it the
segment lists are empty, which is all a frontend needs while the user is
just typing.

| Type | Name | Payload | Reply |
|---|---|---|---|
| 0x02 | `STATUS` | none | `STATUS` |
| 0x10 | `INPUT` | `want`, `keys`: string, 1 to 64 bytes, no control characters | `COMPOSITION` |
| 0x11 | `BACKSPACE` | `want` | `COMPOSITION` |
| 0x12 | `SET_READING` | `want`, `reading`: string, up to 4096 bytes | `COMPOSITION` |
| 0x13 | `CANDIDATES` | `want`, `prefix`: string, up to 4096 bytes | `CANDIDATE_LIST` |
| 0x14 | `COMMIT` | `text`: string, up to 16384 bytes | `ACK` |
| 0x15 | `CANCEL` | none | `ACK` |
| 0x16 | `SET_LEFT_CONTEXT` | `text`: string, up to 4096 bytes | `ACK` |
| 0x17 | `CONFIGURE` | `setting`: u8, then the setting's value | `ACK` |
| 0x18 | `UNDO_COMMIT` (2) | none | `ACK` |
| 0x19 | `PHRASES` (2) | `fixed` | `PHRASE_LIST` |
| 0x1a | `PHRASE_CANDIDATES` (2) | `count`: u8, 0 to 64; `fixed` | `TEXT_LIST` |
| 0x1b | `PHRASE_PAGE` (8) | `start`: u16, 0 to 1023; `count`: u8, 1 to 64; `fixed` | `TEXT_PAGE` |
| 0x1c | `COMMIT_CHOSEN` (12) | `how`: u8, 1 or 2; `text`: string, up to 16384 bytes | `ACK` |
| 0x20 | `USER_DATA` (2) | none | `USER_DATA_STATUS` |
| 0x21 | `SET_LEARNING` (2) | `on`: u8, 0 or 1 | `ACK` |
| 0x22 | `CLEAR_LEARNING` (2) | none | `ACK` |
| 0x23 | `ADD_ENTRY` (2) | `entry` | `COUNT` |
| 0x24 | `REMOVE_ENTRY` (2) | `reading`, `word`: strings, up to 300 bytes each | `COUNT` |
| 0x25 | `LIST_ENTRIES` (2) | `start`: u32 | `ENTRY_LIST` |
| 0x26 | `NEURAL_STATUS` (3) | none | `NEURAL_STATUS` |
| 0x27 | `LIVE_STATUS` (7) | none | `LIVE_STATUS` |
| 0x29 | `EDIT` (7) | `op`: u8, then the operation's fields | `DISPLAY` |
| 0x2a | `DECIDE` (7) | `fixed`, every phrase with its text | `DISPLAY` |
| 0x2b | `CONVERTING` (7) | `on`: u8, 0 or 1 | `DISPLAY` |
| 0x2c | `LIST_LESSONS` (9) | `kind`: u8, 1 spellings or 2 words; `start`: u32; `count`: u16, 0 to 1024; `search`: string, up to 256 bytes, no control characters | `LESSON_PAGE` |
| 0x2d | `FORGET_LESSON` (9) | `reading`, `surface`: strings, 1 to 256 bytes each, no control characters | `COUNT` |
| 0x2e | `LIST_HISTORY` (9) | `start`: u32; `count`: u16, 0 to 1024; `search` as above | `HISTORY_PAGE` |
| 0x30 | `RECONVERT` (4) | `start`: u16, `end`: u16, `text`: string, 1 to 4096 bytes and at most 2048 characters, no control characters | `RECONVERSION` |
| 0x40 | `GET_SETTING` (5) | `name`: printable ASCII, 1 to 64 bytes | `SETTING` |
| 0x41 | `SET_SETTING` (5) | `name` as above; `value`: string, up to 49152 bytes | `ACK` |
| 0x70 | `FORGET_SUGGESTION` (6) | `reading`, `text`: strings, 1 to 1024 bytes each | `COUNT` |
| 0x71 | `SUGGESTION_STATUS` (6) | none | `SUGGESTION_STATUS` |
| 0x72 | `CLEAR_HISTORY` (6) | none | `ACK` |

What they do:

* **`INPUT`** appends typed keys to the composition. The host runs the
  romaji composer and converts the resulting reading. This is the request
  sent for a keystroke; several keys may be sent at once (a paste, or keys
  that queued up). Kana the romaji table has no rule for pass through as
  they are, which is how a frontend with kana input sends them; a voiced or
  semi-voiced sound mark (`゛` `゜`, or their half-width forms) sent right
  after a kana that takes it, with no keys pending, joins it (`か` `゛` →
  `が`), whatever the table says. Symbol keys are sent as frontends type
  them, most of them full-width (`input_symbol` in `proto`); the host's
  tables (the built-in one, and the user's `romaji.table`, which is written
  with the keys as pressed) are read through the same rule, so that a rule
  for `t'i` is one for `t’i`. A connection that has not set a table of its
  own takes a new user table at its next `INPUT` with nothing composed.
* **`BACKSPACE`** removes the last unit of the composition: a pending key,
  or else the last kana.
* **`SET_READING`** replaces the composition with a reading in kana, for
  frontends that compose kana themselves (kana input, reconversion).
  Keys sent with `INPUT` afterwards are appended after it.
* **`CANDIDATES`** asks again about the current reading, typically for more
  candidates than the keystroke reply carried (the user pressed space) or
  for candidates that start with `prefix`. It does not change the reading.
* **`COMMIT`** says that `text` was inserted into the document for the
  current reading. The host appends it to its left context and clears the
  composition. `text` is what was actually committed, which need not be a
  candidate the host offered. If the composition is a reconversion (4)
  whose reading has not changed since the `RECONVERSION`, the commit is
  learned from as one: the text that was in the document teaches nothing,
  and only the stretches the user changed teach, each as if it had been
  typed and corrected on its own. Committing the text unchanged teaches
  nothing. A host that keeps user data also *learns*
  from it: if `text` is a conversion of the reading other than the one the
  host put first, it will be preferred from now on
  ([learning.md](learning.md)). And the host remembers the word class the
  commit ended in, so that the next conversion continues the sentence;
  it keeps that for as long as the left context ends with what was
  committed. Nothing is learned if learning is off, the connection is in
  secure input, or `text` is not a conversion of the reading.
* **`COMMIT_CHOSEN`** (12) is a `COMMIT` of a text the user chose: `how`
  1, from the candidates (a phrase's list included); 2, with a conversion
  key (F6 to F10), a phrase or the whole reading written out by one, or
  by the same form from the block at the end of the list
  ([candidate-list.md](candidate-list.md)). A
  frontend sends it when some phrase of the text is not the one the host
  put first; a text the user accepted as converted or as displayed is a
  `COMMIT`. The host does everything it does for `COMMIT`, and counts the
  choice into what it learns: a spelling the user replaced with a choice
  is not brought back by the language model; the one written in its place
  is held against the model once the user chose it twice, without a plain
  commit turning it around in between; one learned only from plain commits
  is only put first ([learning.md](learning.md#how-sure-a-lesson-is)).
  The host does not tell the two values apart yet.
* **`UNDO_COMMIT`** (2) takes the last `COMMIT` of this connection back:
  what it taught is unlearned and the left context is what it was before.
  A frontend sends it when the user deletes what they have just committed
  (or retypes it). It applies to the last commit, once; with nothing to
  take back it does nothing. What the commit taught is unlearned whatever
  was typed since; the left context is put back only if nothing has set it
  to something else in between.
* **`CANCEL`** clears the composition and leaves the left context alone.
  If the composition is a reconversion (4) whose reading has not changed,
  the text it was made from is back in the document, and the host appends
  that text to the left context, as if it had been committed (not in secure
  input). Nothing is learned.
* **`SET_LEFT_CONTEXT`** replaces the left context: the text before the
  cursor, used to choose between candidates. A frontend sends it when
  composition starts somewhere new. The host keeps only the tail it uses.
* **`PHRASES`** (2) splits the current reading into phrases (文節): each a
  content word with the particles and endings that belong to it, with its
  conversion. `fixed` pins phrases from the left; the rest is converted
  again under those boundaries:

  ```
  fixed  = count:u16 phrase*          at most 1024
  phrase = chars:u16 flags:u8 [text:string]
  ```

  `chars` is the length of the phrase in characters of the reading, at
  least 1. Flag bit 0 says that `text` follows: the phrase must be spelled
  exactly so; without it the host chooses. An empty `fixed` asks for the
  host's own split. To move the first boundary one character to the left a
  frontend sends one phrase with `chars` one smaller than the first phrase
  had; to choose a candidate for a phrase it sends that phrase with `text`.
  The text of the phrases in order is the conversion to show, and to
  `COMMIT`, which is how what the user did here reaches learning.
* **`PHRASE_CANDIDATES`** (2) lists what else the *last* phrase of `fixed`
  could be: up to `count` spellings, best first, always including the
  reading in hiragana and in katakana. The phrases before it are context.
  In a live composition on a version 10 connection, for a phrase that is
  displayed with an `unsure` piece, the phrase as the model would have
  written it comes first.
* **`PHRASE_PAGE`** (8) is the same list in pages: up to `count` texts of
  the list of the last phrase of `fixed`, from index `start`. The list is
  one long list, as if one request could carry it all: its first page is
  what `PHRASE_CANDIDATES` gives for `count`, and the pages after it hold
  the rest of the phrase's list in its order (the same ranking, the same
  rewriting rules; a registered word that only the longer search behind
  the rest finds is not moved in front of the first page), each text once,
  none of the first page again. It ends after at most 1024 texts (the host
  also stops at 128 KiB of text, which only the list of a long phrase
  reaches). A frontend asks for `start` 0 when the window
  opens and, when the user moves past the last candidate it has, for
  `start` equal to the number of texts it has received; it never needs to
  ask for a page it has had.

  The host keeps one such list per connection: the one of the latest
  `start` 0, for its `fixed`, until the reading changes (a new
  revision). A page with `start` above 0 continues it if the revision and
  `fixed` (byte for byte) are those it was made for; otherwise the request
  is answered as a first page, of a new list, with `start` 0 in the reply.
  That happens when another phrase's list was asked for in between, the
  reading changed, or the host is not the one that sent the first page (it
  was restarted, and this is a new connection). A frontend that gets
  `start` 0 for a later page adds what it does not have yet after what it
  shows, and asks on.

  What was sent never changes under the frontend. The first page is kept
  as it was sent; the rest of the list is made when the first page after
  it is asked for, from the state of that moment, and leaves out what the
  first page had. A lesson learned in between (on another connection)
  therefore moves nothing the frontend has; a text it moved up from the
  rest is found once, where the rest has it. What the window shows is
  what the frontend holds, and a commit is of that text.
* **`USER_DATA`** (2) asks what the host keeps for the user.
* **`SET_LEARNING`** (2) switches learning on or off for the user (not just
  for this connection). Off means that nothing is learned *and* that
  nothing learned is applied; what was learned is kept, and comes back
  with on. The switch survives a restart of the host.
* **`CLEAR_LEARNING`** (2) forgets everything that was learned, in memory
  and on disk.
* **`ADD_ENTRY`** (2) adds a word to the user dictionary:

  ```
  entry = reading:string word:string pos:string comment:string
  ```

  `reading` and `word` are 1 to 300 bytes, `comment` up to 300 and `pos`
  up to 64; none contains a control character. `pos` is a part-of-speech
  name as Google Japanese Input and Mozc export it
  ([user-data.md](user-data.md) lists them and what each does). The reply
  counts the entries added: 1, or 0 if the dictionary already had it (same
  reading, word and part of speech; its comment is then replaced).
* **`REMOVE_ENTRY`** (2) removes the entries with this reading and this
  word, whatever their part of speech. The reply counts them.
* **`LIST_ENTRIES`** (2) returns the entries from index `start` on, as many
  as fit in a frame (at most 1024). A frontend pages through with `start`
  set to the previous `start` plus the number it received, until that
  reaches `total`.
* **`LIST_LESSONS`** (9) returns a page of what was learned: with `kind`
  1 the spellings the user chose (a negative weight) or corrected away
  from (a positive one), with 2 the words learned from commits that are in
  no dictionary. Lessons that have decayed away are not listed. The order
  is the last used first (the commit clock, never a date: the host keeps
  none), then by reading and spelling. A non-empty `search` keeps the
  pairs whose reading contains it (in hiragana; katakana is read as
  hiragana) or whose spelling contains it (also without regard to case).
  `count` 0 asks for `total` alone. The page holds as many of the `count`
  pairs from `start` as fit in a frame. It is listed whether learning is
  on or off.
* **`FORGET_LESSON`** (9) forgets one pair of what was learned, whether a
  spelling or a word: it no longer takes part in any conversion, from the
  next request of every connection on (the neural lane's included), and
  is gone from the learning file at the next save, which the host makes at
  once. The reply counts the pairs forgotten: 1, or 0 if there was none.
  Forgetting a spelling leaves the other lessons of its reading; with all
  of them forgotten the reading converts as the dictionary has it. The
  set-aside copy of a damaged learning file is not touched (clearing is
  what deletes it, [user-data.md](user-data.md#damaged-files)).
* **`LIST_HISTORY`** (9) returns a page of the input history as
  `LIST_LESSONS` does of the lessons: (reading, text) pairs, the last used
  first, with the same `search`. A pair is forgotten with
  `FORGET_SUGGESTION`.

  A host that keeps no user data answers these three with
  `UserDataUnavailable`, and one still reading the user's data with
  `NotReady`.
* **`RECONVERT`** (4) makes text that is already in the document the
  composition, in place of whatever was being composed. `text` is a
  stretch of one line of the document and `start..end` a range of its
  characters (`start` ≤ `end` ≤ the number of characters). A non-empty
  range is a selection, which is taken as it is. An empty one is a caret:
  the host takes the phrase (文節) there, found by converting the reading
  of up to 32 characters on each side: the phrase that contains the caret;
  at a boundary between two phrases, the one before, unless it has no
  letter or digit of any script (kana and kanji are letters) and the one
  after has; at the start of the text, the one after. The text before what was taken becomes the left context.
  The host reads the text back to its reading
  ([reconversion.md](reconversion.md)), makes that the composition, and
  answers with the text in phrases, each written exactly as in `text`.
  From then on the composition is like any other: `PHRASES`,
  `PHRASE_CANDIDATES`, `CANDIDATES` and `SET_READING` work on it, and
  `COMMIT` or `CANCEL` ends it. A frontend shows the phrases as the
  conversion, which reads exactly like the document until the user changes
  something. In secure input it works the same way, except that the text
  before the range is not used as context.
* **`NEURAL_STATUS`** (3) asks what the neural lane is doing: for a
  settings page, a diagnostics tool, a benchmark. A frontend does not need
  it to type. Asking also makes the host look again for a model file that
  was missing or wrong, so that whoever installs one sees it picked up.
* **`GET_SETTING`** (5) reads one of the user's settings, and
  **`SET_SETTING`** (5) changes it for every connection of the host and
  keeps it with the user's data. An empty value puts the setting back to
  its default. The settings, their values and defaults are listed in
  [user-data.md](user-data.md#settings); the list is `settings::ALL` in
  `tsubame-ipc`, so that host, frontend and command-line tool check a
  value by the same rules. A name the host does not know is refused with
  `Unsupported`, a value the setting does not take with `InvalidSetting`
  (for `romaji.table`, also a table the host could not type with), and
  the setting is unchanged. One setting, `private` (private mode), is
  kept in the host's memory only and is `off` whenever the host starts;
  while it is `on`, every connection is served as if it had secure input
  on (below), whatever it set itself, and a connection follows a change
  made on another one from its next request on. A host that keeps no user data answers
  `GET_SETTING` with the default, `off` for `live` (generation 0), and refuses `SET_SETTING`
  with `UserDataUnavailable`; one that is still reading the user's data
  answers both with `NotReady`. Unlike `CONFIGURE`, these are the user's
  choices, not the connection's: the text service reads them, the
  command-line tool and the settings window change them (`tsubame
  settings`, `tsubame keys`, `tsubame romaji`), and the host itself uses
  `romaji.table`.
  Nothing is pushed when one changes; a frontend reads them again when
  the generation in a reply may have moved (on Windows: when the focus
  moves, and at the first key release on a new connection).
* **`FORGET_SUGGESTION`** (6) removes one (reading, text) pair from the
  user's input history. A frontend sends it on Ctrl+Delete in the list.
  The reply counts the pairs removed: 1, or 0 if there was none.
  Dictionary words cannot be removed this way.
* **`SUGGESTION_STATUS`** (6) asks whether the host keeps an input
  history, whether this connection is in secure input, and how many pairs
  the history holds. It is answered with `ERROR NotReady` while the host
  is warming. The suggestion settings are not in it: they are the user's
  settings `suggest.*` (`GET_SETTING`), and a change to one applies to
  every connection from its next keystroke.
* **`CLEAR_HISTORY`** (6) forgets the whole input history, in memory and
  on disk. `CLEAR_LEARNING` does this too.
* **`CONFIGURE`** changes a setting of this connection:

  | Setting | Name | Value | Meaning |
  |---|---|---|---|
  | 1 | late updates | `want` | Send updates with up to this many candidates. `candidates` 0 (the default) switches updates off. |
  | 2 | romaji table | string, up to 49152 bytes | Replace the romaji table of this connection (tab-separated, the format of `RomajiTable::from_tsv`), used as given. Empty restores the table the host types with: the user's (`romaji.table`), else the built-in one. Clears the composition. A table that does not parse, or has a rule whose input is longer than 16 characters, is refused with `InvalidSetting` and the old one stays. |
  | 3 | secure input (2) | u8, 0 or 1 | 1: the frontend is somewhere whose text must not be kept (a password field, a private window). While it is on, commits on this connection teach nothing and cannot be taken back, a committed text is not added to the left context (the host drops the context it had and remembers no class of the last word), and nothing typed here reaches the disk. Conversions still use the user dictionary and what was learned before. Off by default; a frontend switches it on *before* the first key and off when it leaves. |
  | 8 | suggestions (6) | u8, 0 to 16 | How many suggestions this connection can show with each composition. 0 (the default) means none. The user's setting `suggest.count` decides how many come, up to this number. No suggestions are sent in secure input, while the user has them switched off (`suggest.show`), or with an empty composition. |

### Secure input

The frontend is the only party that knows where the user is typing, so it
is the frontend that says so. The host's side of the promise is narrow and
checkable: with the setting on, nothing the connection sends ends up in the
learning data or anywhere else outside the memory of that connection, and
that memory holds the current composition only. A frontend built for
version 1 cannot make the statement; such a frontend should not be used
where it matters, or the user should switch learning off.

The composition is limited to 4096 bytes of reading. An `INPUT` that would
exceed it is refused with `LimitExceeded` and changes nothing.

### Live conversion (7)

Live conversion is the user's choice, not the connection's: it is made of
settings of version 5, which the host keeps for everyone with the user's
data ([user-data.md](user-data.md#settings)) and reads when a composition
starts. A change applies from the next composition.

| Setting | Values | Default | Meaning |
|---|---|---|---|
| `live` | `off`, `on` | `on` (`off` before TSU-51) | Live conversion. A host that keeps no user data answers `off`. |
| `live.preset` | `steady`, `eager`, `calm`, `held`, `raw` | `steady` | The display policy, by name. |
| `live.policy` | a line of printable ASCII, up to 512 bytes | empty | A display policy in the text form of [live-conversion.md](live-conversion.md#settings-and-presets) (`calm,pause=500`); if set, it is used instead of `live.preset`. `SET_SETTING` refuses one that does not parse with `InvalidSetting`. |
| `live.enter` | `twice`, `shown`, `convert` | `twice` (`shown` before TSU-60) | What Enter does while part of the text is still kana: convert, and commit on a second Enter (if converting changes nothing, the first commits); commit as shown; convert and commit. The host does not act on it; the frontend does. |

A host that keeps no user data has the defaults, and live conversion off.
A sandboxed connection has no live conversion at all
([Sandboxed connections](#sandboxed-connections)).

* **`LIVE_STATUS`** asks what the next composition will get: whether live
  conversion is on, the policy it runs, and what the host has measured
  (the reply below). It is answered with `NotReady` while the host is
  warming.

* **`EDIT`** changes the composition at the caret and returns what to
  display:

  ```
  op 1 INSERT       keys:string        1 to 64 bytes, as for INPUT
  op 2 BACKSPACE                       the last pending key, or else the kana before the caret
  op 3 DELETE                          the kana after the caret
  op 4 CARET        to:u16             the caret to this character of the reading (past the end: the end)
  op 5 SET_READING  caret:u16 reading:string   up to 4096 bytes; replaces the reading
  op 6 FLUSH                           the user wants the conversion now (Enter)
  ```

  Keys are composed at the caret. Pending keys are settled first (as far as
  they make kana; a trailing `n` is `ん`) by `DELETE`, `CARET` and anything
  that moves the caret. The reading in `DISPLAY` does not contain pending
  keys: they are sent apart, in `pending`, and shown at the caret. An edit
  that would make the reading longer than 4096 bytes is refused with
  `LimitExceeded` and changes nothing. With live conversion off, `EDIT`
  works the same and the display is the reading as typed, in one piece.

* **`DECIDE`** says that the user decided how the start of the composition
  is written: the phrases in `fixed`, from the first character, each with
  its text (a phrase without text does not decode: `InvalidMessage`). From then on
  nothing automatic changes that text: not the dictionary, not the model,
  not a timer. Only another `DECIDE`, or the user deleting into it, does. A
  frontend sends it when the user chose a candidate or moved a phrase
  boundary, with the phrases up to and including the last one the user
  touched.

* **`CONVERTING`** says that the user opened (1) or closed (0) the candidate
  list. While it is open the display is the user's: results that arrive are
  set aside, timers do nothing. `PHRASES` sent in a live composition
  without `fixed` splits the reading as it is displayed, so that opening the
  candidates does not change what the user sees.

**Mixing.** A connection may use requests of protocol 1 to 5 and 6 in turn.
A request of protocol 1 to 3 that changes the reading (`INPUT`,
`BACKSPACE`, `SET_READING`) ends live conversion for the composition: the
caret goes to the end and replies are `COMPOSITION`s from then on.
`COMMIT` and `CANCEL` end the composition either way. A frontend should
choose one way per composition.

**Reconversion.** `RECONVERT` (4) gives up any composition, a live one too,
and the composition it makes is not live: the user asked for that
conversion, so no display policy runs on it and no `DISPLAY` is pushed for
it, whatever the settings. A frontend commits or cancels it before sending
`EDIT` again; an `EDIT` sent while it lasts would start a live composition
with its reading, as typed.

**Commit.** In a live composition the frontend commits with `COMMIT` as
before, with the text the user accepted, or `COMMIT_CHOSEN` (12) with a
text the user chose. If that is exactly what was
displayed while part of it was still kana waiting to be converted, the host
does not take it as a correction to learn from ([learning.md](learning.md)).

## Replies

```
STATUS          0x82   state:u8 protocol_version:u16 dictionary_entries:u32
                       connections:u16 late_updates_available:u8
                       host_version:string(32)
STATUS_PROTECTIONS 0x83 the body of STATUS, then wanted:u16 held:u16           (13)
                       privileges:u8
COMPOSITION     0x90   revision:u32 flags:u8 kana:string pending:string
                       reading:string candidates
CANDIDATE_LIST  0x91   revision:u32 flags:u8 candidates
ACK             0x92   revision:u32
PHRASE_LIST     0x93   revision:u32 flags:u8 count:u16 (reading:string text:string)*   (2)
TEXT_LIST       0x94   revision:u32 flags:u8 count:u8 text:string*                     (2)
TEXT_PAGE       0x9B   revision:u32 flags:u8 start:u16 count:u8 text:string*           (8)
COUNT           0x95   count:u32                                                       (2)
ENTRY_LIST      0x96   total:u32 start:u32 count:u16 entry*                            (2)
LESSON_PAGE     0x9C   generation:u32 total:u32 start:u32 count:u16                    (9)
                       (reading:string surface:string weight:i32)*
HISTORY_PAGE    0x9D   generation:u32 total:u32 start:u32 count:u16                    (9)
                       (reading:string text:string)*
USER_DATA_STATUS 0x97  flags:u8 entries:u32 lessons:u32                                (2)
LIVE_STATUS     0x99   flags:u8 policy:string patience_millis:u32 pause_millis:u32     (7)
                       answers:u16 gaps:u16
DISPLAY         0x9A   revision:u32 flags:u8 caret:u16 reading:string                  (7)
                       pending:string count:u16 piece* count:u8 suggestion*
NEURAL_STATUS   0x98   state:u8 restrictions:u16 threads:u16 worker_pid:u32            (3)
                       starts:u32 faults:u32 timeouts:u32 verified:u32
                       changed:u32 abandoned:u32 budget_millis:u32
                       start_millis:u32 hash_millis:u32 load_millis:u32
                       warm_micros:u32 last_micros:u32 longest_micros:u32
                       cancel_micros:u32 model:string(64) runtime:string(255)
RECONVERSION    0xB0   revision:u32 flags:u8 start:u16 end:u16 count:u16               (4)
                       (reading:string text:string)*
SETTING         0xC0   generation:u32 flags:u8 value:string                            (5)
SUGGESTED       0xF0   the body of COMPOSITION, then suggestions                       (6)
SUGGESTION_STATUS 0xF1 flags:u8 history:u32                                            (6)
ERROR           0xFF   code:u16

candidates = count:u8 candidate*
candidate  = text:string cost:u32 segment_count:u16 segment*
segment    = reading:string surface:string known:u8
suggestions = count:u8 suggestion*                                                     (6)
suggestion  = text:string reading:string source:u8
```

* `kana` is the kana produced so far and `pending` the typed keys that do
  not form a kana yet; a frontend shows `kana` followed by `pending` when it
  shows the raw input. `reading` is what was converted (a trailing `n`
  counts as `ん`).
* Candidates are best first. `cost` is the engine's cost as a signed 32-bit
  value, lower is better, comparable only within one list. `known` is 0 for
  a segment the dictionary did not know.
* Flag bit 0 (`truncated`) says that fewer candidates than available were
  sent because the frame would have been too large. At most 64 candidates
  and 1024 segments per candidate are ever sent; strings in replies are at
  most 32768 bytes.

* `PHRASE_LIST`: flag bit 0 (`found`) is 0, and the list empty, if the
  reading cannot be split as `fixed` asks: the lengths go past its end, or
  a phrase cannot be spelled as its `text`. At most 1024 phrases; the
  readings of the phrases, in order, are the whole reading. A reading with
  more phrases than fit in a frame is answered with `LimitExceeded`.
* `TEXT_LIST`: flag bit 0 is `truncated`, as for candidates.
* `TEXT_PAGE` (8): flag bit 0 (`more`) says that the list may go on after
  this page; other bits must be 0. `start` is the index of the first text
  sent: the request's, or 0 for the first page of a new list (above). At
  most 64 texts, none empty, as many as fit in a frame; `start` plus
  `count` is at most 1024, and a page with `more` has at least one text and
  ends before 1024. On a first page `more` means that the page is full: the
  next may be empty. On a later page it is exact. A page that starts at or
  after the end of the list is empty, without `more`.
* `ENTRY_LIST`: `total` is the size of the user dictionary and `start` the
  index of the first entry sent (`total`, with no entries, if the request
  asked for more than there is).
* `RECONVERSION` (4): flag bit 0 (`found`) says that something was taken.
  `start..end` are then the characters of the request's `text` that became
  the composition (the selection, or the phrase at the caret; never empty)
  and the phrases, at least one and at most 1024, spell exactly those
  characters; their readings in order are the new reading. Without `found`
  (nothing at the caret, nothing readable, or more than the host reads
  back at once, which is 256 characters) `start`, `end` and `count` are
  0, and the host's composition is empty. A decoder refuses any other
  combination. A reading too long for a frame is answered with
  `LimitExceeded`, and nothing changes but the composition, which is
  given up.
* `USER_DATA_STATUS`: flag bit 0 `available` (the host keeps user data at
  all), bit 1 `learning` (it is switched on), bit 2 `secure_input` (this
  connection switched it on itself; private mode does not set it);
  `entries` is the size of the user dictionary and `lessons` the number
  of reading-spelling pairs learned. Counts only: what was learned is
  returned by `LIST_LESSONS` (9) alone.
* `LESSON_PAGE` and `HISTORY_PAGE` (9): `total` is the number of pairs
  that match the search, `start` the index of the first pair in the page,
  and `count` the number in it; `start + count` is at most `total`, unless
  `count` is 0. `generation` changes whenever what was learned (for
  `LESSON_PAGE`) or the input history (for `HISTORY_PAGE`) changes, and is
  read before the page is made; a client reading a list in pages starts
  again when it moves, so that no pair is missed or shown twice. `weight`
  is the lesson's weight now: below 0 the spelling comes earlier, above 0
  later. Every reading, spelling and text is 1 to 256 bytes with no
  control character; a decoder refuses any other.

* `SETTING`: flag bit 0 (`user_set`) says that the user set the value; if
  not, `value` is the default (from a host that keeps no user data, `off`
  for `live`). A value equal to the default is not kept as the user's.
  `generation` counts the changes to any of
  the user's settings since the host started, from 1; the same generation
  in two replies means that nothing changed in between. On a sandboxed
  connection it counts only changes to the settings that connection may
  read, so that it says nothing about the others. It is 0 from a
  host that keeps no user data, whose settings never change. A new
  connection may be to a new host whose count started again: a frontend
  compares generations within one connection only.
* `LIVE_STATUS` (7): what the next composition will get, from the settings
  and from what the host has measured. Flag bit 0 (`enabled`): the `live`
  setting is on. `policy` is the display policy it runs, as a line of
  [live-conversion.md](live-conversion.md#settings-and-presets) (`live.policy` if it
  is set and valid, `live.preset` otherwise); at most 512 bytes of
  printable ASCII. `patience_millis` is how long a word waits for the model
  (0 if the host has no model to wait for) and `pause_millis` how long a
  pause is, adapted to the answer times and key gaps the host has measured,
  of which it counts `answers` and `gaps` (at most 64 each are kept, in
  memory only).
* `DISPLAY` (7): what to show for the composition.

  ```
  piece = chars:u16 state:u8 flags:u8 text:string     flag bit 0: settled
                                                      flag bit 1: unsure (10)
                                                      flag bit 2: model_changed (11)
  ```

  `reading` is the whole reading, before and after the caret, without the
  pending keys; `caret` is in characters of it (the length of the reading:
  at the end); `pending` is the keys typed at the caret that do not form a
  kana yet. The pieces cover the reading in order: each covers `chars`
  characters (at least 1) and shows `text`; their `chars` add up to the
  length of the reading. `state` is 0 kana (as typed), 1 the dictionary's
  conversion, 2 verified by the model, 3 decided by the user; `settled`
  says nothing automatic will change the piece any more. `unsure` (10)
  marks a piece the model read and would almost have written otherwise:
  only a piece of state 2, only on a connection of version 10 or later, and
  never in secure input, in private mode or without the lane; the decoder
  refuses it on a piece of state 0. Neighbouring unsure pieces form one
  marked stretch. `model_changed` (11) marks a piece that the model wrote
  differently from the dictionary's own conversion of the same reading
  (under the same locked text): only a piece of state 2, only on a
  connection of version 11 or later, with the same exceptions as
  `unsure`; the decoder refuses it on any other state. A piece can have
  both. A piece the user chose or edited (state 3) never has either.
  Flags of the
  message: bit 0 `changed` (not what the previous display of this
  composition showed), bit 1 `more` (the host may still push a display
  without a key: a timer is armed or a result is awaited), bit 2 `live`
  (live conversion is on for this composition). The decoder refuses a
  display whose pieces do not add up to the reading or whose caret lies
  outside it. A frontend shows the texts in order with `pending` at the
  caret, and may style pieces by state.

  After the pieces comes the composition's suggestions, as in
  `SUGGESTED`: `count` 0 to 16 (0: none; on this message an empty list is
  sent as a count of 0), then the suggestions. They are what `SUGGESTED`
  would carry for the same reading on the same connection, with one more
  condition: only while the caret is at the end of the reading. A pushed
  `DISPLAY` repeats the list of the reply it follows. Committing one works
  as after `SUGGESTED`.
* `SUGGESTED` (6): `count` is 1 to 16. An empty list is sent as
  `COMPOSITION`, never as `SUGGESTED`. `text` and `reading` are 1 to 1024
  bytes each.
  * `reading` is the whole reading of the suggestion, which begins with
    what was typed.
  * `source` is 1 for the input history, 2 for the user dictionary and 3
    for the system dictionary. A frontend reads any other value as "not
    from the history".

  To take a suggestion, a frontend sends `COMMIT` with its `text`. The
  host then takes it for the suggestion's whole reading, as long as the
  composition is still the one the suggestion came with. So the commit is
  learned and recorded like a conversion.
* `SUGGESTION_STATUS` (6): flag bit 0 `stored` (the host keeps user
  data), bit 1 `secure_input` (this connection has it on); other bits must
  be 0. `history` is the number of (reading, text) pairs in the input
  history. These are counts only: what is in the history is returned by
  `LIST_HISTORY` (9) alone.
* `STATUS`: `late_updates_available` is 1 if switching late updates on
  will produce updates: the neural lane is working, or is expected back
  (it is starting, restarting its process, or resting). It is 0 if the host
  converts with the dictionary alone, for whatever reason. On a sandboxed
  connection `connections` and `late_updates_available` are always 0.
* `STATUS_PROTECTIONS` (13): the reply to `STATUS` on a connection of
  version 13 or later, other than a sandboxed one. `wanted` is what the
  host asked for as it started and `held` what it found in force when it
  checked afterwards, from inside, both as bits: 1 no privileges but the
  one to pass through directories (`SeChangeNotifyPrivilege`), 2 no
  dynamic code, 4 no legacy extension points, 8 no images from remote
  shares, 16 no images labelled low integrity, 32 the system directory
  searched first for DLLs, 64 strict handle checks, 128 only images signed
  by Microsoft. A bit of `wanted` missing from `held` did not take; a bit
  of `held` not in `wanted` was put in force by something else. Bits a
  frontend does not know are to be kept, not refused: they name what a
  newer host takes away. `privileges` is how many privileges the host's
  token has left (on Windows 1: the one kept), 255 if more or unknown. A
  Windows host asks for all eight; a host on macOS or Linux takes nothing
  away yet and sends zeros. What each means:
  [ipc-security.md](ipc-security.md#the-hosts-own-confinement).
* `NEURAL_STATUS`: numbers and names of things the host was started with;
  nothing about what was typed.

  | `state` | | Means |
  |---|---|---|
  | 0 | off | the host was started without the lane |
  | 1 | starting | the inference process is being started or is loading the model |
  | 2 | ready | conversions are verified |
  | 3 | no model | no model file where the host looks for one |
  | 4 | wrong model | the file there is not the pinned model (its SHA-256 differs) |
  | 5 | no runtime | the inference program is missing or was built without a runtime |
  | 6 | no sandbox | the inference process could not give up its rights, and was given nothing to do |
  | 7 | too slow | the model runs, but too slowly on this machine to be of use (hosts before December 2026; a host now rests instead, state 9) |
  | 8 | restarting | the inference process ended or hung; another is being started |
  | 9 | paused | verifications kept running out of time, or the pass at start-up did not fit the time one gets; the lane rests for a few seconds and tries again |
  | 10 | failed | the inference process could not be started, several times in a row |
  | 11 | old processor | the inference program needs instructions this processor lacks |

  In states 0, 3 to 7, 10 and 11 the host converts with the dictionary
  alone. That is a state, not an error: no request fails because of it. A
  value a frontend does not know is to be read as "not working".

  `restrictions` says what was taken away from the running inference
  process, as bits: 1 it cannot open files, 2 no sockets, 4 no new
  processes, 8 it runs at lowered priority, 16 it leaves no core dump
  ([ipc-security.md](ipc-security.md) says what each means per system);
  0 while no process is running. `threads` is the number of threads the
  model may compute with (the inference process runs each pass on as many
  of them as are fast at the moment, down to one), `worker_pid` the
  process (0 if none). `starts` and
  `faults` count inference processes started and lost; `verified`,
  `changed` (of those, the ones whose result was not the dictionary's
  first candidate), `abandoned` (the reading moved on) and `timeouts`
  count verifications. `budget_millis` is the time one verification may
  take (0: unlimited). The rest are times: of the latest start (in all,
  hashing the model file, loading it), of one pass over a long sentence
  measured at that start on the fastest thread count (`warm_micros`), of
  the latest verification, of
  the longest one, and the longest a verification took to stop after its
  reading had moved on. `model` and `runtime` are printable ASCII: the
  name of the model in the list the host pins, and what the inference
  process says it runs on.

### Revisions

Every reply that describes the composition carries a `revision`: a number
the host assigns, which changes whenever the reading changes (`INPUT`,
`BACKSPACE`, `SET_READING`, `COMMIT`, `CANCEL`, `RECONVERT`, a new romaji
table). It
identifies one state of the reading on one connection. Compare revisions
for equality only. Every `EDIT`, `DECIDE` and `CONVERTING` (7) gets a new
revision, whether or not the reading changed: a pushed `DISPLAY` is then
always for the state the latest reply described or a later one.

## Updates

```
UPDATE  0xA0   seq = 0
               revision:u32 source:u8 flags:u8 candidates
```

After answering a request, the host may keep working on the same reading
with a slower, better model and send what it finds as an `UPDATE`: a
complete replacement for the candidate list of the reading with that
`revision`.

* `source`: 1 the neural lane, 0x7f the stub used in tests. A frontend does
  not need to care.
* Flag bit 0: truncated, as above. Flag bit 1 (`last`): no more updates
  will follow for this revision.
* Updates are off until the frontend switches them on with `CONFIGURE`.

**The rule for the frontend:** apply an update only if its `revision` is
the revision of the composition currently on screen; otherwise drop it. The
user typing on always changes the revision, so an update that arrives late
is recognisable without clocks or cancellation messages. Since the frontend
knows the current revision only once the reply to its latest request has
arrived, it must also drop updates that arrive while a reading-changing
request is outstanding. The reference clients do both and count what they
dropped.

**The rule for the host:** never send an update for a revision that is no
longer current, as far as it can tell; abandon the work when the reading
changes. This is an optimisation. Correctness rests on the frontend's rule,
because the two can always cross on the wire.

The host gives a frontend a short time (250 ms by default) to accept an
update. A frontend that does not read loses the update, not the host's
attention.

**`DISPLAY` pushed (7).** In a live composition the host also pushes
`DISPLAY` messages (`seq` 0) between keys: when a result of the model
arrived or a timer of the policy fired and the display changed. They need
no `CONFIGURE`. The host pushes a display only after the reply to the
request that started its revision has been written, and only for the
current revision; the frontend applies the same rule as for updates: a
pushed `DISPLAY` whose revision is not the one of its latest reply is
dropped. Results of the model for an older reading are not dropped by the
host in a live composition: they go to the display policy, which uses what
still applies to the reading as it is now.

### What the neural lane sends

The updates come from the host's neural lane: a small language model, run
in a process of its own, that reads the dictionary's first candidate and
says where it would have written something else; the host then looks for
the best conversion the model does not object to
([the lane's README](../crates/tsubame-neural/README.md)). For a frontend
this comes to four things.

* **One update per reading, when the model is done.** The update is `last`.
  Its first candidate is the *verified* conversion; the dictionary's own
  candidates follow, without the verified one a second time. Very often the
  verified conversion is the candidate the frontend already has first: the
  update then says "confirmed". A reading the model had no time for gets no
  update. There is no "nothing changed" message and no promise that an
  update comes at all.
* **The best there is at the moment, in every reply.** Once a reading has
  been verified, replies about that reading have the verified conversion
  first as well: `CANDIDATE_LIST` (if it starts with the `prefix` asked
  for), and the `COMPOSITION` of a request that left the kana as they were.
  Before that they have the dictionary's draft, as always. A frontend that
  asks for candidates therefore never gets less than what it was pushed.
  `PHRASE_LIST` is the dictionary's split and does not know about the
  verified conversion; a frontend that edits phrases starts from the
  dictionary's.
* **Keys that are not a kana yet are not the model's business.** What is
  verified is the kana of the composition. A key that only adds to
  `pending` (the `k` of a `か` to come) starts a new revision, as it always
  did, but neither starts a verification nor ends one that is running. Its
  `COMPOSITION` has, if the kana before it are verified already, their
  verified conversion with the pending keys appended; if they are verified
  a moment later, the update is sent for the revision current by then. A
  trailing `n`, which the reading counts as `ん`, is verified as `ん`.
* **What the frontend does with it is the frontend's decision.** The host
  delivers results and revisions. Whether text that is on screen is
  replaced, when, and how visibly, is not decided here and nothing in the
  protocol assumes an answer.

When updates stop, nothing else changes: the lane has no model, the
machine is too slow or too busy, the inference process is being
restarted. Requests are answered by the dictionary at the same speed
either way, and `NEURAL_STATUS` says which it is.

**What is this host's behaviour and not the protocol's.** Today the host
gives the model a fixed time per reading (500 ms by default), abandons a
verification as soon as the kana change, and sends nothing for a reading
that is no longer current. None of that is promised. What the protocol
fixes is that an update names the revision it is for, and that the
consumer decides by it. A result for a reading that has been overtaken is
not worthless: the text before the point of change may still stand, and
the display policy ([live-conversion.md](live-conversion.md)) can use it,
and in a live composition (7) the host hands them to it. Outside live
conversion a later host may keep such results too, or send them under a
message of their own; a frontend
that follows the rule above is unaffected either way, because it drops
what is not for its current revision. The inference process knows nothing
of revisions at all: it answers questions about text, and the host
decides what an answer is still good for.

Learning sees the lane too. If a frontend has had a verified conversion
for a moment (250 ms by default: long enough to have been displayed) and
then commits something else for that reading, the commit counts as a
correction of the verified conversion as well as of the dictionary's, and
the model will not bring it back for that reading
([learning.md](learning.md)). The protocol has no way for a frontend to say
what was actually on screen when the user committed; the time is a guess
in its place.

In secure input nothing is verified: the reading never leaves the host
process, and no update is sent.

`tsubame-host --stub-late-updates <ms>` replaces the lane with a stub that
pushes the dictionary's second candidate after a fixed delay: a frontend
under development can see an update change the first candidate on every
reading, without a model.

## Errors

| Code | Name | Meaning | Connection |
|---|---|---|---|
| 1 | `Unsupported` | Unknown request type or setting | stays open |
| 2 | `InvalidMessage` | The frame could not be decoded | closed |
| 3 | `HandshakeRequired` | Anything before `HELLO`, or a second `HELLO` | closed |
| 4 | `VersionUnsupported` | No protocol version in common | closed |
| 5 | `NotReady` | The engine is still warming up; try again shortly | stays open |
| 6 | `EngineUnavailable` | The host has no usable dictionary | stays open |
| 7 | `LimitExceeded` | The request would exceed a limit of the composition | stays open |
| 8 | `InvalidSetting` | The value of a setting was not acceptable (of `CONFIGURE` or, 5, of `SET_SETTING`) | stays open |
| 9 | `Internal` | The host failed while handling the request | closed |
| 10 | `UserDataUnavailable` (2) | The host keeps no user data: it was started without, or the data directory could not be trusted | stays open |
| 11 | `DictionaryFull` (2) | The user dictionary has reached its limit of 100,000 entries | stays open |
| 12 | `NotPermitted` | A sandboxed connection made a request it may not make ([Sandboxed connections](#sandboxed-connections)) | stays open |

An `ADD_ENTRY` whose reading or word is empty once surrounding white space
is removed is refused with `InvalidSetting`, and so is one whose reading
then starts with `#` or `!`: the host's file would read that line back as
a comment ([user-data.md](user-data.md)).

Unknown codes must be treated as non-fatal errors of the request.

After the handshake, a frame whose type the host does not know, but whose
header is intact, is answered with `Unsupported` under its `seq`, so that
a newer frontend can probe for a feature. Anything else that does not
decode ends the connection: after a framing or decoding error the two
sides no longer agree on where messages start.

When the host closes a connection after an error reply, it first waits a
moment (up to 200 ms) for the frontend to read the reply and close its own
end, and ignores whatever else arrives. Closing at once could discard the
reply before the frontend has seen why it was refused.

## What both sides may rely on

The host, about any frontend:

* never reads more than one maximal frame into memory per connection, and
  never allocates from a length field before checking it against the limit
  for that field;
* closes a connection that does not complete its handshake, or leaves a
  frame half-sent, within a timeout (2 s by default each; sending slowly
  does not extend it);
* gives up on a frontend that does not accept a reply within a timeout
  (2 s by default) and closes that connection; meanwhile the other
  connections are served as usual, updates included;
* serves at most 256 connections; further ones are closed at once without
  a reply;
* survives its own bugs per request: a panic while handling a request is
  answered with `Internal`, that connection is closed, and the others
  continue.

A frontend, about the host. There are two reference clients in
`tsubame-ipc`, and both implement exactly this:

* `client::Client`, with `client::Supervisor`, for a frontend that owns its
  process: a thread reads from the host, and another reconnects;
* `inline::InlineClient`, with `inline::Link`, for a frontend that lives
  inside somebody else's process and must not own threads there (the
  Windows text service): every call runs on the calling thread, pushed
  updates are picked up during a call or when the frontend polls, and a
  host that died while the frontend was idle is noticed by the next call or
  poll.

`Client` and `InlineClient` speak versions 1 to 13. `InlineClient` has the
requests the Windows text service needs: the version 1 requests; of
version 2 `PHRASES`, `PHRASE_CANDIDATES`, `UNDO_COMMIT`, secure input, the
user data status and pushed updates; `RECONVERT` of version 4;
`GET_SETTING` of version 5; of version 6 the suggestions setting and
`FORGET_SUGGESTION`; of version 7 `EDIT`, `DECIDE`, `CONVERTING` and
the pushed `DISPLAY`; `PHRASE_PAGE` of version 8; `COMMIT_CHOSEN`
of version 12; and the host's protections in `STATUS` of version 13,
which the text service does not ask for and the test probe does (the user dictionary, the learning switches, changing
a setting, the input history as a whole and `LIVE_STATUS` are the
command-line tool's business and stay with `Client`, and so do
`NEURAL_STATUS` of version 3, which a frontend does not need, and the lists
of version 9, which are the settings program's). An older
host refuses the newer requests as unsupported; the connection stays
usable, and the frontend falls back to what that version can do (without
version 4, 変換 with nothing composed does nothing; without version 5, the
settings are their defaults; without version 6, no list of suggestions
appears; without version 7, the text stays kana until Space whatever the
settings; without version 8, a phrase's list ends at 64 candidates;
without version 9, the settings program shows how much was learned but not
what; without version 10, nothing is marked as unsure; without version
11, nothing is marked as changed by the model; without version 12, a
choice is sent as a plain `COMMIT`, and the model is not held back by
it; without version 13, `tsubame-host status` and the probe cannot tell
what the host took away from itself).

A host that does not answer in time is treated differently from one that is
absent. `Link` then tries nothing for a second, then for twice as long, up
to a minute, and the connection made after such a pause is on probation:
connecting and every call get 30 ms instead of the usual deadline until one
call has been answered. A host that hangs for good therefore costs the
application's thread one full deadline, and after that 30 ms at ever longer
intervals, instead of a full deadline at every key.

The rules:

* every call has a deadline (by default 250 ms in the threaded client and
  150 ms in the thread-free one, whose calls are made on an application's
  own thread). When it passes, the call fails and the connection is closed,
  because the state of the composition on the host is no longer known;
* when the host exits or is killed, a call in progress fails at once and so
  does every later call, without waiting for a timeout;
* a reply that does not decode, does not match the request, or carries the
  wrong `seq` ends the connection.

In every one of those cases the frontend's job is to let the key through
unconverted and reconnect without making a keystroke wait for it.
`Supervisor` reconnects on its own thread and can start the host if none
is running; `Link` reconnects when the frontend next calls it, no more
often than a growing pause allows, and asks the frontend to start the host.
The frontend may decline until a host is needed for typing (the Windows text
service does where the host would be ended with the application's job); the
link then asks again at its next attempt and counts a host as on its way.

## Sandboxed connections

On Windows the user's ordinary host has a second endpoint for processes in
a sandbox (AppContainers: Store applications, the Start menu's search,
Settings; and low-integrity processes). Who may use it, and why it is
built this way, is in
[ipc-security.md](ipc-security.md#sandboxed-processes). The protocol on it
is the same, every version included; what differs is what the host does:

* **Requests.** `HELLO`, `STATUS`, `INPUT`, `BACKSPACE`, `SET_READING`,
  `CANDIDATES`, `PHRASES`, `PHRASE_CANDIDATES`, `COMMIT`, `CANCEL`,
  `SET_LEFT_CONTEXT`, `UNDO_COMMIT`, `RECONVERT` (version 4),
  `GET_SETTING` (version 5) for `keys.preset`, `keys.table` and
  `input.method` only (its `generation` then counts changes of these
  three alone), `PHRASE_PAGE` (version 8), `COMMIT_CHOSEN` (version 12),
  and
  `CONFIGURE` with late updates or secure input. Any other request,
  including any added in a later version (live conversion's, version 7,
  among them), and `GET_SETTING` for any other name, including a setting
  added later, is answered with `ERROR NotPermitted` and the connection
  stays open. In particular
  nothing reads or changes the user dictionary or the learning (the lists
  of version 9 and `FORGET_LESSON` included), no
  setting can be changed (`SET_SETTING`), no romaji table can be set, and
  nothing of suggestions (version 6) is allowed: `CONFIGURE` suggestions,
  `SUGGESTION_STATUS`, `FORGET_SUGGESTION`, `CLEAR_HISTORY`. A sandboxed
  connection's compositions never carry suggestions. A `Link` that applies
  a setting to every connection goes without one refused this way.
  `RECONVERT` is allowed because the text it sends is the application's
  own document, which the user is editing: it is part of typing, and its
  reply tells no more than a conversion of the reading it finds would.
  The key table's settings are readable so that a text service in a
  sandbox treats keys as it does everywhere else. `PHRASE_PAGE` is allowed
  because its pages are the rest of the list `PHRASE_CANDIDATES` begins,
  of the connection's own reading: a longer answer to the same question.
* **Learning.** Conversions use the user dictionary and what was learned,
  as on any connection. Commits teach nothing, renew nothing and are not
  recorded in the input history, a commit after `RECONVERT` included; the left context they leave is the
  connection's own, as always. `UNDO_COMMIT` answers `ACK` and has nothing
  to unlearn.
* **Candidates: texts in their order.** Conversions use the user's words
  and lessons, but nothing in a reply tells a candidate's source: each
  candidate's `cost` is its place in the list (0, 1, 2, …; lower is still
  better), and its segments, if asked for, are one segment with the whole
  reading and text, `known` 1. The form is the same as on any connection.
  `PHRASE_LIST`, `TEXT_LIST`, `TEXT_PAGE` and `RECONVERSION` carry readings
  and texts only and are as on any connection. Why:
  [ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection).
* **Updates.** Late updates can be switched on, and never come: nothing of
  a sandboxed connection is passed to the neural lane.
* **No live conversion** (version 7): `LIVE_STATUS`, `EDIT`, `DECIDE` and
  `CONVERTING` are refused, the live settings cannot be read, and nothing
  is pushed. A text service there converts on Space, as with live
  conversion off. Why: [ipc-security.md](ipc-security.md#the-contract-of-a-sandboxed-connection).
* **`STATUS`** says 0 connections and no late updates, and is `STATUS`
  whatever the version: a sandboxed client is not told what the host took
  away from itself (13).
* **Limits**, in addition to those of every connection: a reading of at
  most 1,536 bytes (`LimitExceeded` beyond, and for a `RECONVERT` whose
  text reads longer); at most 4 sandboxed
  connections per application and 32 in all, in a room of their own that
  ordinary connections do not share (further ones are closed at once
  without a reply); new ones are accepted at 20 per second on average,
  the rest wait; each connection gets a quarter of a second of the
  host's time per second (saved up to one second), and all sandboxed
  connections together one second per second (saved up to one second). A
  connection that has used more of its own, or whose requests find the
  share of all used up, is not read until there is time again, which a
  frontend sees as a slower reply.

The error code is new without a new protocol version: frontends treat an
unknown code as a non-fatal error of the request, and an ordinary
connection never gets it.

## Example

The user types `ne`, `ko`, then the host finds something better, then the
user types on. Bodies only; integers written in decimal.

```
-> HELLO      seq=1  "TSBM" 1 3
<- HELLO_ACK  seq=1  version=3 state=Ready
-> CONFIGURE  seq=2  setting=1 want={candidates=3}
<- ACK        seq=2  revision=0
-> INPUT      seq=3  want={1} keys="n"
<- COMPOSITION seq=3 revision=1 kana="" pending="n" reading="ん" [ん]
-> INPUT      seq=4  want={1} keys="e"
<- COMPOSITION seq=4 revision=2 kana="ね" pending="" reading="ね" [根]
-> INPUT      seq=5  want={1} keys="ko"
<- COMPOSITION seq=5 revision=3 kana="ねこ" pending="" reading="ねこ" [猫]
<- UPDATE     seq=0  revision=3 last [ネコ, 猫, 根子]      applied: 3 is current
-> INPUT      seq=6  want={1} keys="g"
<- COMPOSITION seq=6 revision=4 kana="ねこ" pending="g" reading="ねこg" [ネコg]
-> INPUT      seq=7  want={1} keys="a"
<- UPDATE     seq=0  revision=4 ...                        dropped: a request is outstanding
<- COMPOSITION seq=7 revision=5 kana="ねこが" pending="" reading="ねこが" [猫が]
```

(The model preferred `ネコ` here; had it agreed with `猫`, the update would
have been `[猫, ネコ, 根子]`. The `g` is not a kana yet, so the reply to it
keeps the verified `ネコ`. `が` makes a new reading, which starts from the
dictionary's draft again.)

The user then moves a phrase boundary, picks another spelling, commits,
and thinks better of it (version 2):

```
-> SET_READING seq=8  want={1} reading="ねこがさかなをたべる"
<- COMPOSITION seq=8  revision=6 ... [猫が魚を食べる]
-> PHRASES    seq=9  fixed=[]
<- PHRASE_LIST seq=9  revision=6 found [ねこが/猫が, さかなを/魚を, たべる/食べる]
-> PHRASES    seq=10 fixed=[{chars=2}]
<- PHRASE_LIST seq=10 revision=6 found [ねこ/猫, が/が, さかなを/魚を, たべる/食べる]
-> PHRASE_CANDIDATES seq=11 count=5 fixed=[{chars=2}]
<- TEXT_LIST  seq=11 revision=6 [猫, ネコ, ねこ]
-> PHRASES    seq=12 fixed=[{chars=2 text="ネコ"}]
<- PHRASE_LIST seq=12 revision=6 found [ねこ/ネコ, が/が, さかなを/魚を, たべる/食べる]
-> COMMIT     seq=13 text="ネコが魚を食べる"          learned: ねこ is ネコ for this user
<- ACK        seq=13 revision=7
-> UNDO_COMMIT seq=14                                 the user deleted it: unlearned
<- ACK        seq=14 revision=7
```

A long list in pages (version 8): the user types `kou`, opens the window
and moves past its 64th candidate, then further:

```
-> SET_READING seq=15 want={1} reading="こう"
<- COMPOSITION seq=15 revision=8 ... [こう]
-> PHRASE_PAGE seq=16 start=0 count=64 fixed=[{chars=2}]
<- TEXT_PAGE  seq=16 revision=8 start=0 more [...]                        64 texts
-> PHRASE_PAGE seq=17 start=64 count=64 fixed=[{chars=2}]
<- TEXT_PAGE  seq=17 revision=8 start=64 more [...]                       64 more
-> PHRASE_PAGE seq=18 start=128 count=64 fixed=[{chars=2}]
<- TEXT_PAGE  seq=18 revision=8 start=128 more [...]
```

The window shows them in pages of its own (nine, say); a page of the
protocol is only how many the frontend has.

## What is not in the protocol

* A rule for what to display when an update arrives. See
  [Updates](#updates): the host delivers, the frontend decides.
* A way for a commit to say which candidate the user was looking at.
* A state machine for the candidate window. The host answers questions
  about the current reading (`CANDIDATES`, `PHRASES`,
  `PHRASE_CANDIDATES`, `PHRASE_PAGE`); which phrase has the focus and what
  is highlighted is the frontend's business, and nothing of it is kept on
  the host. The host keeps the list a frontend pages through (version 8),
  not where in it the user is.
* A way for the host to read the application's document. A reconversion
  is given the text the frontend chose to send, a stretch of one line;
  the host never asks for more.
* A way to read what was learned. It can be counted, switched off and
  cleared; it cannot be listed over the protocol.
* Importing a dictionary file: a tool reads the file and sends its entries
  one by one (`tsubame userdict import` does).
* Any message a frontend could use to make the host read or write a file
  of its choosing, or run anything. Settings are values, never paths; the
  one directory the host writes to is chosen when it is started.
